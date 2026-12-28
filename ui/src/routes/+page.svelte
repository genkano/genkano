<script lang="ts">
	import Button from '#lib/components/Button.svelte';
	import FloorPlan from '#lib/components/FloorPlan.svelte';
	import demo from '#lib/demo/home.json';
	import { lampsOf, roomLight, summary } from '#lib/lighting.ts';
	import type { Room, Snapshot } from '#lib/model.ts';

	const snapshot = demo as Snapshot;
	const { floors } = snapshot.home;

	let lamps = $state(lampsOf(snapshot));
	let shown = $state(floors[0].id);

	const litRooms = $derived(
		floors
			.flatMap((floor) => floor.rooms)
			.filter((room) => roomLight(lamps.filter((lamp) => lamp.room === room.id)) > 0).length
	);

	function toggle(room: Room, on: boolean) {
		for (const lamp of lamps) if (lamp.room === room.id) lamp.on = on;
	}

	function turnOff() {
		for (const lamp of lamps) lamp.on = false;
	}
</script>

<svelte:head><title>Maison · Rusty Home</title></svelte:head>

<header>
	<div>
		<h1>Maison</h1>
		<p aria-live="polite">{summary(litRooms)}</p>
	</div>
	<Button disabled={litRooms === 0} onclick={turnOff}>Tout éteindre</Button>
</header>

<fieldset>
	<legend>Étage affiché</legend>
	{#each floors as floor (floor.id)}
		<label>
			<input type="radio" name="floor" value={floor.id} bind:group={shown} />{floor.name}
		</label>
	{/each}
</fieldset>

<main>
	{#each floors as floor (floor.id)}
		<div class={['floor', { hidden: floor.id !== shown }]}>
			<p class="name">{floor.name}</p>
			<FloorPlan {floor} {lamps} ontoggle={toggle} />
		</div>
	{/each}
</main>

<footer>
	Maison simulée, aucun appareil réel n’est relié. <a href="/systeme">Système visuel</a>
</footer>

<style>
	header,
	fieldset,
	main,
	footer {
		max-width: 64rem;
		margin-inline: auto;
		padding-inline: var(--space-5);
	}

	header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		padding-block: var(--space-5) var(--space-4);
	}

	fieldset {
		display: flex;
		gap: var(--space-2);
		margin-block: 0 var(--space-4);
		padding-block: 0;
		border: 0;
	}

	legend {
		position: absolute;
		overflow: hidden;
		width: 1px;
		height: 1px;
		clip-path: inset(50%);
	}

	label {
		display: grid;
		flex: 1;
		min-height: var(--touch);
		border: var(--line) solid var(--ink);
		border-radius: var(--radius);
		place-items: center;
		font-weight: var(--strong);
		cursor: pointer;
	}

	label:has(:checked) {
		background: var(--ink);
		color: var(--ground);
	}

	label:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	input {
		position: absolute;
		opacity: 0;
	}

	.name {
		display: none;
		margin-bottom: var(--space-3);
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.hidden {
		display: none;
	}

	footer {
		padding-block: var(--space-5);
		font-size: var(--text-s);
	}

	@media (min-width: 48rem) {
		fieldset {
			display: none;
		}

		main {
			display: grid;
			grid-template-columns: repeat(2, minmax(0, 1fr));
			gap: var(--space-6);
		}

		.floor,
		.name {
			display: block;
		}
	}
</style>
