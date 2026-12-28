<script lang="ts">
	import { beforeNavigate, goto } from '$app/navigation';
	import Button from '#lib/components/Button.svelte';
	import PlanCanvas from '#lib/components/PlanCanvas.svelte';
	import Stepper from '#lib/components/Stepper.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Plan } from '#lib/model.ts';
	import {
		addFloor,
		addRoom,
		centerOf,
		metres,
		planSummary,
		removeFloor,
		removeRoom,
		resizeFloor,
		resizeRoom,
		STEP
	} from '#lib/plan.ts';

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
		if (navigation.willUnload || !confirm('Quitter sans enregistrer le plan ?')) {
			navigation.cancel();
		}
	});

	async function save() {
		if (!plan) return;
		const unnamed = plan.floors
			.flatMap((floor) => [floor, ...floor.rooms])
			.some(({ name }) => name.trim() === '');
		if (unnamed) {
			problem = 'Donne un nom à chaque étage et à chaque pièce.';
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
		problem = added ? null : 'Il n’y a plus de place. Agrandis l’étage ou réduis une pièce.';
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

<svelte:head><title>Dessiner le plan · Rusty Home</title></svelte:head>

<header>
	<div>
		<h1>Dessiner le plan</h1>
		{#if floor}
			<p>{floor.name}, {planSummary(floor)}</p>
		{:else if connection.account && !connection.admin}
			<p>Seul un administrateur peut dessiner le plan.</p>
		{:else}
			<p>Connexion à la maison</p>
		{/if}
	</div>
	<div class="actions">
		<a href="/">Annuler</a>
		<Button disabled={!plan || saving} aria-busy={saving} onclick={save}>Enregistrer</Button>
	</div>
</header>

<p class="problem" role="alert">{problem}</p>

{#if plan && floor}
	<main>
		<div class="drawing">
			<fieldset>
				<legend>Étage à dessiner</legend>
				{#each plan.floors as { id, name } (id)}
					<label>
						<input
							type="radio"
							name="floor"
							checked={id === floor.id}
							onchange={() => {
								floorId = id;
								if (mode === 'rooms') selected = undefined;
							}}
						/>{name}
					</label>
				{/each}
				<button type="button" onclick={newFloor}>Ajouter un étage</button>
			</fieldset>
			<!-- La hauteur reste dans l'écran : la largeur suit les proportions de l'étage. -->
			<div class="sheet" style:--ratio={floor.width / floor.length}>
				<PlanCanvas {plan} {floor} {devices} {mode} bind:selected />
			</div>
		</div>

		<section aria-label="Réglages">
			<fieldset class="modes">
				<legend>À dessiner</legend>
				<label>
					<input
						type="radio"
						name="mode"
						checked={mode === 'rooms'}
						onchange={() => choose('rooms')}
					/>Pièces
				</label>
				<label>
					<input
						type="radio"
						name="mode"
						checked={mode === 'devices'}
						onchange={() => choose('devices')}
					/>Appareils
				</label>
			</fieldset>

			{#if mode === 'rooms'}
				{#if room}
					<label class="field">Nom de la pièce<input type="text" bind:value={room.name} /></label>
					<div class="steppers">
						{#each [['Largeur', 'width'], ['Longueur', 'length']] as const as [label, side] (side)}
							<Stepper
								{label}
								value={metres(room.area[side])}
								onchange={(direction) =>
									plan &&
									resizeRoom(plan, floor, room, {
										...room.area,
										[side]: room.area[side] + direction * STEP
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
						Retirer la pièce
					</Button>
				{:else}
					<label class="field">Nom de l’étage<input type="text" bind:value={floor.name} /></label>
					<div class="steppers">
						{#each [['Largeur', 'width'], ['Longueur', 'length']] as const as [label, side] (side)}
							<Stepper
								{label}
								value={metres(floor[side])}
								onchange={(direction) => resizeFloor(floor, side, direction * 50)}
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
							Retirer l’étage
						</Button>
					{/if}
				{/if}
				<button type="button" class="add" onclick={newRoom}>Ajouter une pièce</button>
			{:else}
				{#if device}
					<label class="field">
						{device.name}
						<select
							value={plan.placements[device.id]?.room ?? ''}
							onchange={(event) => placeIn(event.currentTarget.value)}
						>
							<option value="">Sans place</option>
							{#each plan.floors as { id, name, rooms } (id)}
								<optgroup label={name}>
									{#each rooms as { id, name } (id)}
										<option value={id}>{name}</option>
									{/each}
								</optgroup>
							{/each}
						</select>
					</label>
					<p>Touche le plan pour choisir l’endroit exact.</p>
				{:else}
					<p>
						{devices.length === 0
							? 'Aucun appareil trouvé pour l’instant.'
							: 'Choisis un appareil, sur le plan ou dans la liste.'}
					</p>
				{/if}
				{#if unplaced.length > 0}
					<h2>À placer</h2>
					<ul>
						{#each unplaced as { id, name } (id)}
							<li>
								<button
									type="button"
									aria-pressed={selected === id}
									onclick={() => (selected = id)}
								>
									{name}
								</button>
							</li>
						{/each}
					</ul>
				{/if}
			{/if}
		</section>
	</main>
{/if}

<style>
	header,
	main,
	.problem {
		max-width: 72rem;
		margin-inline: auto;
		padding-inline: var(--space-5);
	}

	header {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-3) var(--space-4);
		padding-block: var(--space-5) var(--space-3);
	}

	.actions {
		display: flex;
		align-items: center;
		gap: var(--space-4);
	}

	.actions a {
		display: grid;
		min-height: var(--touch);
		place-items: center;
		font-weight: var(--strong);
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

	.sheet {
		width: min(100%, 62dvh * var(--ratio));
		margin-inline: auto;
	}

	fieldset {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
		margin: 0 0 var(--space-4);
		padding: 0;
		border: 0;
	}

	legend {
		position: absolute;
		overflow: hidden;
		width: 1px;
		height: 1px;
		clip-path: inset(50%);
	}

	fieldset label,
	fieldset button {
		display: grid;
		min-height: var(--touch);
		padding-inline: var(--space-4);
		border: var(--line) solid currentColor;
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		font-weight: var(--strong);
		place-items: center;
		cursor: pointer;
	}

	fieldset button {
		border-style: dashed;
	}

	fieldset label:has(:checked) {
		border-color: var(--ink);
		background: var(--ink);
		color: var(--ground);
	}

	fieldset label:has(:focus-visible) {
		outline: var(--line) solid currentColor;
		outline-offset: 2px;
	}

	fieldset input {
		position: absolute;
		opacity: 0;
	}

	section {
		display: flex;
		flex-direction: column;
		gap: var(--space-4);
		padding: var(--space-5);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
	}

	section :focus-visible {
		outline-color: var(--on-panel);
	}

	.modes {
		margin: 0;
	}

	.modes label {
		flex: 1;
	}

	.modes label:has(:checked) {
		border-color: var(--on-panel);
		background: var(--on-panel);
		color: var(--on-light);
	}

	.field {
		display: grid;
		gap: var(--space-1);
		color: var(--on-panel-quiet);
		font-size: var(--text-s);
	}

	.field input,
	.field select {
		width: 100%;
		min-height: calc(var(--touch) + var(--space-1));
		padding-inline: var(--space-3);
		border: 0;
		border-radius: var(--radius);
		background: var(--lamp-on);
		color: var(--on-light);
		font: var(--strong) var(--text-l) var(--font);
	}

	.steppers {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: var(--space-4);
	}

	.add {
		min-height: calc(var(--touch) + var(--space-2));
		border: 0;
		border-radius: var(--radius);
		background: var(--light);
		color: var(--on-light);
		font-weight: var(--strong);
	}

	h2 {
		font-size: var(--text-m);
	}

	ul {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li button {
		min-height: var(--touch);
		padding-inline: var(--space-4);
		border: 0;
		border-radius: var(--radius);
		background: var(--track);
		color: var(--on-panel);
		overflow-wrap: anywhere;
	}

	li button[aria-pressed='true'] {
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
