<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { Toggle } from '@ui-sdk/svelte/toggle';
	import { beforeNavigate, goto } from '$app/navigation';
	import Button from '#lib/components/Button.svelte';
	import Choice from '#lib/components/Choice.svelte';
	import Field from '#lib/components/Field.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Link from '#lib/components/Link.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Picker from '#lib/components/Picker.svelte';
	import PlanCanvas from '#lib/components/PlanCanvas.svelte';
	import Stepper from '#lib/components/Stepper.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Plan } from '#lib/model.ts';
	import {
		addFloor,
		addRoom,
		centerOf,
		MAX_FLOOR,
		MIN_FLOOR,
		MIN_SIDE,
		planSummary,
		removeFloor,
		removeRoom,
		resizeFloor,
		resizeRoom,
		STEP
	} from '#lib/plan.ts';

	/** Le choix « Sans place ». Aucune pièce n'a ce nom : le modèle refuse un identifiant vide. */
	const NOWHERE = '';

	const connection = getConnection();
	const devices = $derived(connection.live.home.devices);

	let plan = $state<Plan>();
	/** Le numéro et le contenu du plan au début du dessin. */
	let origin = { revision: 0, json: '' };
	let floorId = $state<string>();
	let mode = $state<'rooms' | 'devices'>('rooms');
	let selected = $state<string>();
	let problem = $state<string | null>(null);
	let saving = $state(false);

	const floor = $derived(plan?.floors.find(({ id }) => id === floorId) ?? plan?.floors[0]);
	const room = $derived(
		mode === 'rooms' ? floor?.rooms.find(({ id }) => id === selected) : undefined
	);
	const device = $derived(
		mode === 'devices' ? devices.find(({ id }) => id === selected) : undefined
	);
	const unplaced = $derived(devices.filter(({ id }) => !plan?.placements[id]));

	// Le dessin part du plan actuel, puis vit sa vie jusqu'à l'enregistrement.
	$effect(() => {
		if (connection.status !== 'open' || !connection.admin || plan) return;
		const { home, revision } = connection.live;
		const placements = home.devices.flatMap(({ id, placement }) =>
			placement ? [[id, placement] as const] : []
		);
		const copy: Plan = structuredClone(
			$state.snapshot({
				floors: home.floors,
				placements: Object.fromEntries(placements)
			})
		);
		origin = { revision, json: JSON.stringify(copy) };
		if (copy.floors.length === 0) addFloor(copy);
		plan = copy;
	});

	const changed = () => plan !== undefined && JSON.stringify(plan) !== origin.json;

	beforeNavigate((navigation) => {
		if (saving || !changed()) return;
		if (navigation.willUnload || !confirm(t('Quitter sans enregistrer le plan ?'))) {
			navigation.cancel();
		}
	});

	async function save() {
		if (!plan) return;
		const unnamed = plan.floors
			.flatMap((floor) => [floor, ...floor.rooms])
			.some(({ name }) => name.trim() === '');
		if (unnamed) {
			problem = t('Donne un nom à chaque étage et à chaque pièce.');
			return;
		}
		saving = true;
		problem = changed() ? await connection.savePlan(origin.revision, $state.snapshot(plan)) : null;
		if (problem === null) await goto('/');
		saving = false;
	}

	function choose(next: typeof mode) {
		mode = next;
		selected = undefined;
	}

	function newFloor() {
		if (!plan) return;
		floorId = addFloor(plan).id;
		selected = undefined;
	}

	function newRoom() {
		if (!plan || !floor) return;
		const added = addRoom(plan, floor);
		problem = added ? null : t('Il n’y a plus de place. Agrandis l’étage ou réduis une pièce.');
		if (added) selected = added.id;
	}

	function placeIn(id: string) {
		if (!plan || !device) return;
		for (const floor of plan.floors) {
			const room = floor.rooms.find((room) => room.id === id);
			if (!room) continue;
			plan.placements[device.id] = centerOf(room);
			floorId = floor.id;
			return;
		}
		delete plan.placements[device.id];
	}
</script>

<svelte:head><title>{t('Dessiner le plan')} · Rusty Home</title></svelte:head>

<div class="top">
	<PageHeader
		title={t('Dessiner le plan')}
		text={floor
			? `${floor.name}, ${planSummary(floor)}`
			: connection.account && !connection.admin
				? t('Seul un administrateur peut dessiner le plan.')
				: t('Connexion à la maison')}
	>
		<Link class="button plain" href="/">{t('Annuler')}</Link>
		<Button
			confirm={t('Remplacer le plan de la maison par ce dessin.')}
			disabled={!plan || saving}
			aria-busy={saving}
			onclick={save}
		>
			{t('Enregistrer')}
		</Button>
	</PageHeader>
</div>

<p class="problem" role="alert">{problem}</p>

{#if plan && floor}
	<main>
		<div class="drawing">
			<div class="floors">
				<Choice
					label={t('Étage à dessiner')}
					quiet
					options={plan.floors.map(({ id, name }) => ({ value: id, name }))}
					value={floor.id}
					onchange={(id) => {
						floorId = id;
						if (mode === 'rooms') selected = undefined;
					}}
				/>
				<Button variant="plain" onclick={newFloor}>
					<Icon name="plus" />{t('Ajouter un étage')}
				</Button>
			</div>
			<!-- La hauteur reste dans l'écran : la largeur suit les proportions de l'étage. -->
			<div class="sheet" style:--ratio={floor.width / floor.length}>
				<PlanCanvas {plan} {floor} {devices} {mode} bind:selected />
			</div>
		</div>

		<section aria-label={t('Réglages')}>
			<Choice
				label={t('À dessiner')}
				quiet
				options={[
					{ value: 'rooms', name: t('Pièces') },
					{ value: 'devices', name: t('Appareils') }
				]}
				value={mode}
				onchange={choose}
			/>
			{#if mode === 'rooms'}
				{#if room}
					<Field label={t('Nom de la pièce')} bind:value={room.name} />
					<div class="steppers">
						{#each [[t('Largeur'), 'width'], [t('Longueur'), 'length']] as const as [label, side] (side)}
							<Stepper
								{label}
								value={room.area[side] / 100}
								min={MIN_SIDE / 100}
								max={floor[side] / 100}
								step={STEP / 100}
								unit="meter"
								onchange={(metres) =>
									plan &&
									resizeRoom(plan, floor, room, {
										...room.area,
										[side]: Math.round(metres * 100)
									})}
							/>
						{/each}
					</div>
					<Button
						variant="outlined"
						onclick={() => {
							if (plan) removeRoom(plan, floor, room);
							selected = undefined;
						}}
					>
						{t('Retirer la pièce')}
					</Button>
				{:else}
					<Field label={t('Nom de l’étage')} bind:value={floor.name} />
					<div class="steppers">
						{#each [[t('Largeur'), 'width'], [t('Longueur'), 'length']] as const as [label, side] (side)}
							<Stepper
								{label}
								value={floor[side] / 100}
								min={MIN_FLOOR / 100}
								max={MAX_FLOOR / 100}
								step={0.5}
								unit="meter"
								onchange={(metres) =>
									resizeFloor(floor, side, Math.round(metres * 100) - floor[side])}
							/>
						{/each}
					</div>
					{#if plan.floors.length > 1}
						<Button
							variant="outlined"
							onclick={() => {
								if (plan) removeFloor(plan, floor);
								floorId = undefined;
							}}
						>
							{t('Retirer l’étage')}
						</Button>
					{/if}
				{/if}
				<Button variant="light" onclick={newRoom}>{t('Ajouter une pièce')}</Button>
			{:else}
				{#if device}
					<div class="where">
						<strong>{device.name}</strong>
						<Picker
							label={t('Pièce, {name}', { name: device.name })}
							value={plan.placements[device.id]?.room ?? NOWHERE}
							options={[
								{ value: NOWHERE, label: t('Sans place') },
								...plan.floors.flatMap(({ name: group, rooms }) =>
									rooms.map(({ id, name }) => ({ value: id, label: name, group }))
								)
							]}
							onchange={placeIn}
						/>
					</div>
					<p>{t('Touche le plan pour choisir l’endroit exact.')}</p>
				{:else}
					<p>
						{devices.length === 0
							? t('Aucun appareil trouvé pour l’instant.')
							: t('Choisis un appareil, sur le plan ou dans la liste.')}
					</p>
				{/if}
				{#if unplaced.length > 0}
					<h2>{t('À placer')}</h2>
					<ul>
						{#each unplaced as { id, name } (id)}
							<li>
								<Toggle
									class="unplaced"
									pressed={selected === id}
									onPressedChange={() => (selected = id)}
								>
									{name}
								</Toggle>
							</li>
						{/each}
					</ul>
				{/if}
			{/if}
		</section>
	</main>
{/if}

<style>
	.top,
	main,
	.problem {
		max-width: var(--page);
		margin-inline: auto;
		padding-inline: var(--space-5);
	}

	.top {
		padding-block: var(--space-5) var(--space-4);
	}

	.problem:not(:empty) {
		margin-bottom: var(--space-3);
		font-weight: var(--strong);
	}

	main {
		display: grid;
		gap: var(--space-5);
		padding-bottom: var(--space-5);
	}

	.drawing {
		min-width: 0;
	}

	.floors {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
		margin-bottom: var(--space-4);
	}

	.sheet {
		width: min(100%, 62dvh * var(--ratio));
		margin-inline: auto;
	}

	section {
		display: flex;
		flex-direction: column;
		gap: var(--space-4);
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--panel);
		box-shadow: var(--raised);
		color: var(--on-panel);
	}

	section :global(:focus-visible) {
		outline-color: var(--on-panel);
	}

	.steppers {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: var(--space-2);
	}

	.where {
		display: grid;
		gap: var(--space-2);
	}

	strong,
	h2 {
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	ul {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li :global(.unplaced) {
		min-height: var(--touch);
		padding-inline: var(--space-4);
		border: 0;
		border-radius: var(--radius);
		background: var(--track);
		color: var(--on-panel);
		overflow-wrap: anywhere;
	}

	li :global(.unplaced[data-pressed]) {
		background: var(--light);
		color: var(--on-light);
	}

	@media (min-width: 48rem) {
		main {
			grid-template-columns: minmax(0, 1fr) 22rem;
			align-items: start;
		}

		.sheet {
			width: min(100%, 76dvh * var(--ratio));
			margin-inline: 0;
		}
	}
</style>
