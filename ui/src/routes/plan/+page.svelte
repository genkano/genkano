<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { Toggle } from '@ui-sdk/svelte/toggle';
	import { beforeNavigate, goto } from '$app/navigation';
	import Button from '#lib/components/Button.svelte';
	import Choice from '#lib/components/Choice.svelte';
	import Field from '#lib/components/Field.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import LengthField from '#lib/components/LengthField.svelte';
	import Link from '#lib/components/Link.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Picker from '#lib/components/Picker.svelte';
	import PlanCanvas from '#lib/components/PlanCanvas.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { LENGTHS, written } from '#lib/length.ts';
	import { measure } from '#lib/lengths.svelte.ts';
	import { shownOf } from '#lib/live.ts';
	import type { Plan } from '#lib/model.ts';
	import { cornersOf, shaped, wallLength, type Shape } from '#lib/outline.ts';
	import {
		addCorner,
		addFloor,
		addRoom,
		centerOf,
		finished,
		MAX_FLOOR,
		MIN_FLOOR,
		MIN_SIDE,
		mirror,
		planSummary,
		removeCorner,
		removeFloor,
		removeRoom,
		resizeFloor,
		resizeRoom,
		resizeWall,
		reshape,
		type Part
	} from '#lib/plan.ts';

	const SHAPES: { shape: Shape; name: string }[] = [
		{ shape: 'rectangle', name: t('Rectangle') },
		{ shape: 'l', name: t('En L') },
		{ shape: 't', name: t('En T') },
		{ shape: 'cut', name: t('Coin coupé') }
	];
	const drawn = (shape: Shape) =>
		shaped(shape, { x: 3, y: 3, width: 18, length: 18 }, Math.round)
			.map(({ x, y }) => `${x},${y}`)
			.join(' ');

	/** Le choix « Sans place ». Aucune pièce n'a ce nom : le modèle refuse un identifiant vide. */
	const NOWHERE = '';

	const connection = getConnection();
	/** Un appareil masqué garde sa place dans le plan, sans encombrer le dessin. */
	const devices = $derived(shownOf(connection.live));

	let plan = $state<Plan>();
	/** Le numéro et le contenu du plan au début du dessin. */
	let origin = { revision: 0, json: '' };
	let floorId = $state<string>();
	let mode = $state<'rooms' | 'devices'>('rooms');
	let selected = $state<string>();
	/** Le coin ou le mur choisi dans la pièce. */
	let part = $state<Part>();
	let blocked = $state<'shape' | 'size' | 'wall'>();
	let problem = $state<string | null>(null);
	let saving = $state(false);

	const floor = $derived(plan?.floors.find(({ id }) => id === floorId) ?? plan?.floors[0]);
	const room = $derived(
		mode === 'rooms' ? floor?.rooms.find(({ id }) => id === selected) : undefined
	);
	const corners = $derived(room ? cornersOf(room) : []);
	const wall = $derived(part?.kind === 'wall' && part.index < corners.length ? part.index : 0);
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
		if (copy.floors.length === 0) addFloor(copy, measure.lengths);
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
		problem = changed()
			? await connection.savePlan(origin.revision, finished($state.snapshot(plan)))
			: null;
		if (problem === null) await goto('/');
		saving = false;
	}

	function pick(id: string | undefined) {
		selected = id;
		part = undefined;
		blocked = undefined;
	}

	/** Un réglage de la pièce. S'il est gêné, le panneau le dit sous la commande touchée. */
	function attempt(where: 'shape' | 'size' | 'wall', done: boolean) {
		blocked = done ? undefined : where;
	}

	function choose(next: typeof mode) {
		mode = next;
		pick(undefined);
	}

	function newFloor() {
		if (!plan) return;
		floorId = addFloor(plan, measure.lengths).id;
		pick(undefined);
	}

	function newRoom() {
		if (!plan || !floor) return;
		const added = addRoom(plan, floor, measure.lengths);
		problem = added ? null : t('Il n’y a plus de place. Agrandis l’étage ou réduis une pièce.');
		if (added) pick(added.id);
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

<svelte:head><title>{t('Dessiner le plan')} · Genkano</title></svelte:head>

<div class="top">
	<PageHeader
		title={t('Dessiner le plan')}
		text={floor
			? `${floor.name}, ${planSummary(floor, measure.lengths)}`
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

{#snippet obstacle(where: typeof blocked)}
	<p class="obstacle" role="alert">
		{#if blocked === where}{t('Il n’y a pas la place : une pièce ou le bord de l’étage gêne.')}{/if}
	</p>
{/snippet}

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
						if (mode === 'rooms') pick(undefined);
					}}
				/>
				<Button variant="plain" onclick={newFloor}>
					<Icon name="plus" />{t('Ajouter un étage')}
				</Button>
			</div>
			<!-- La hauteur reste dans l'écran : la largeur suit les proportions de l'étage. -->
			<div class="sheet" style:--ratio={floor.width / floor.length}>
				<PlanCanvas {plan} {floor} {devices} {mode} bind:selected bind:part />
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
					<div class="group" role="group" aria-label={t('Forme')}>
						<h2>{t('Forme')}</h2>
						<div class="shapes">
							{#each SHAPES as { shape, name } (shape)}
								<Button
									variant="outlined"
									onclick={() => {
										part = undefined;
										if (plan) attempt('shape', reshape(plan, floor, room, shape, measure.lengths));
									}}
								>
									<svg viewBox="0 0 24 24" aria-hidden="true">
										<polygon points={drawn(shape)} />
									</svg>
									{name}
								</Button>
							{/each}
							{#if room.outline}
								{#each [['x', t('Retourner de gauche à droite')], ['y', t('Retourner de haut en bas')]] as const as [axis, name] (axis)}
									<Button
										variant="outlined"
										onclick={() => {
											part = undefined;
											if (plan) attempt('shape', mirror(plan, floor, room, axis));
										}}
									>
										{name}
									</Button>
								{/each}
							{/if}
						</div>
						{@render obstacle('shape')}
					</div>
					{#if !room.outline}
						<div class={['sizes', measure.lengths]}>
							{#each [[t('Largeur'), 'width'], [t('Longueur'), 'length']] as const as [label, side] (side)}
								<LengthField
									{label}
									value={room.area[side]}
									min={MIN_SIDE}
									max={floor[side]}
									onchange={(size) =>
										plan && attempt('size', resizeRoom(plan, floor, room, side, size))}
								/>
							{/each}
						</div>
						{@render obstacle('size')}
					{/if}
					<div class="group" role="group" aria-label={t('Murs et coins')}>
						<h2>{t('Murs et coins')}</h2>
						<p>
							{t(
								'Tire un mur ou un coin sur le plan. Pour un L, ajoute un coin à un mur, puis tire une de ses moitiés.'
							)}
						</p>
						{#if part?.kind === 'corner'}
							<Button
								variant="outlined"
								disabled={corners.length <= 3}
								onclick={() => {
									if (plan && part) attempt('wall', removeCorner(plan, floor, room, part.index));
									part = undefined;
								}}
							>
								{t('Retirer le coin {number}', { number: part.index + 1 })}
							</Button>
						{:else}
							<Picker
								label={t('Mur à régler')}
								value={String(wall)}
								options={corners.map((_, index) => ({
									value: String(index),
									label: t('Mur {number}, {length}', {
										number: index + 1,
										length: written(wallLength(corners, index), measure.lengths)
									})
								}))}
								onchange={(index) => (part = { kind: 'wall', index: Number(index) })}
							/>
							{#if room.outline}
								<LengthField
									label={t('Longueur du mur {number}', { number: wall + 1 })}
									value={wallLength(corners, wall)}
									min={1}
									max={Math.hypot(floor.width, floor.length)}
									onchange={(length) =>
										plan && attempt('wall', resizeWall(plan, floor, room, wall, length))}
								/>
							{/if}
							<Button
								variant="outlined"
								onclick={() => {
									const added = plan && addCorner(plan, floor, room, wall);
									attempt('wall', Boolean(added));
									if (added) part = added;
								}}
							>
								{t('Ajouter un coin au mur {number}', { number: wall + 1 })}
							</Button>
						{/if}
						{@render obstacle('wall')}
					</div>
					<Button
						variant="outlined"
						onclick={() => {
							if (plan) removeRoom(plan, floor, room);
							pick(undefined);
						}}
					>
						{t('Retirer la pièce')}
					</Button>
				{:else}
					<Field label={t('Nom de l’étage')} bind:value={floor.name} />
					<div class={['sizes', measure.lengths]}>
						{#each [[t('Largeur'), 'width'], [t('Longueur'), 'length']] as const as [label, side] (side)}
							<LengthField
								{label}
								value={floor[side]}
								min={MIN_FLOOR}
								max={MAX_FLOOR}
								onchange={(size) => resizeFloor(floor, side, size)}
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
				<Choice
					label={t('Mesures sur cet écran')}
					options={LENGTHS}
					value={measure.lengths}
					onchange={(lengths) => (measure.lengths = lengths)}
				/>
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

	.sizes {
		display: grid;
		gap: var(--space-2);
	}

	/* Les pieds et les pouces prennent déjà toute la largeur. */
	.sizes.metric {
		grid-template-columns: repeat(2, minmax(0, 1fr));
	}

	.group {
		display: grid;
		gap: var(--space-3);
		justify-items: start;
	}

	.group > :global(.stepper) {
		justify-self: stretch;
	}

	.obstacle:empty {
		display: none;
	}

	.group p:not(.obstacle) {
		color: var(--on-panel-quiet);
		font-size: var(--text-s);
	}

	.shapes {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	.shapes svg {
		width: 1.25rem;
		height: 1.25rem;
		fill: none;
		stroke: currentColor;
		stroke-width: 2;
		stroke-linejoin: round;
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
