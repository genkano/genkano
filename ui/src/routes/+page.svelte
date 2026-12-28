<script lang="ts">
	import { onMount } from 'svelte';
	import Button from '#lib/components/Button.svelte';
	import DeviceList from '#lib/components/DeviceList.svelte';
	import FloorPlan from '#lib/components/FloorPlan.svelte';
	import { Connection } from '#lib/connection.svelte.ts';
	import { lampsOf, roomLight, summary } from '#lib/lighting.ts';
	import type { Room } from '#lib/model.ts';

	const connection = new Connection();
	onMount(() => connection.open());

	const { live, status, ready } = $derived(connection);
	const floors = $derived(live.home.floors);
	const unplaced = $derived(live.home.devices.filter((device) => !device.placement));
	const lamps = $derived(lampsOf(live));

	let chosen = $state<string>();
	const shown = $derived(floors.some((floor) => floor.id === chosen) ? chosen : floors[0]?.id);

	const litRooms = $derived(
		floors
			.flatMap((floor) => floor.rooms)
			.filter((room) => roomLight(lamps.filter((lamp) => lamp.room === room.id)) > 0).length
	);

	const notice = $derived(
		status === 'lost'
			? 'Connexion au serveur perdue. Nouvel essai en cours.'
			: status === 'open' && !live.online
				? 'Zigbee2MQTT ne répond pas. Les valeurs affichées peuvent être anciennes.'
				: null
	);

	function power(id: string, on: boolean) {
		live.problem = null;
		connection.send(id, { command: 'set_power', value: on });
	}

	function toggle(room: Room, on: boolean) {
		for (const lamp of lamps) {
			if (lamp.room === room.id && lamp.available && lamp.on !== on) power(lamp.id, on);
		}
	}

	function turnOff() {
		for (const lamp of lamps) if (lamp.available && lamp.on) power(lamp.id, false);
	}
</script>

<svelte:head><title>Maison · Rusty Home</title></svelte:head>

<header>
	<div>
		<h1>Maison</h1>
		{#if status === 'connecting'}
			<p>Connexion à la maison</p>
		{:else if floors.length > 0}
			<p aria-live="polite">{summary(litRooms)}</p>
		{/if}
	</div>
	{#if floors.length > 0}
		<Button disabled={!ready || litRooms === 0} onclick={turnOff}>Tout éteindre</Button>
	{/if}
</header>

<div class="notices" role="status">
	{#if notice}
		<p>{notice}</p>
	{/if}
	{#if live.problem}
		<p>
			{live.problem}
			<button type="button" onclick={() => (live.problem = null)}>Fermer</button>
		</p>
	{/if}
</div>

{#if floors.length > 1}
	<fieldset>
		<legend>Étage affiché</legend>
		{#each floors as floor (floor.id)}
			<label>
				<input
					type="radio"
					name="floor"
					value={floor.id}
					checked={floor.id === shown}
					onchange={() => (chosen = floor.id)}
				/>{floor.name}
			</label>
		{/each}
	</fieldset>
{/if}

<main>
	{#if floors.length > 0}
		<div class="floors">
			{#each floors as floor (floor.id)}
				<div class={['floor', { hidden: floor.id !== shown }]}>
					<p class="name">{floor.name}</p>
					<FloorPlan {floor} {lamps} {ready} ontoggle={toggle} />
				</div>
			{/each}
		</div>
	{/if}
	{#if unplaced.length > 0}
		<section>
			<h2>Appareils sans place sur le plan</h2>
			<DeviceList
				devices={unplaced}
				{live}
				{ready}
				onpower={(device, on) => power(device.id, on)}
			/>
		</section>
	{:else if status === 'open' && live.online && live.home.devices.length === 0}
		<p>Aucun appareil trouvé. Ajoute-les d’abord dans Zigbee2MQTT.</p>
	{/if}
</main>

<footer>
	{#if live.simulated}Maison simulée, aucun appareil réel n’est relié.{/if}
	<a href="/systeme/">Système visuel</a>
</footer>

<style>
	header,
	fieldset,
	main,
	footer,
	.notices {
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

	.notices p {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		min-height: calc(var(--touch) + var(--space-2));
		margin-bottom: var(--space-4);
		padding: var(--space-1) var(--space-4);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
	}

	.notices button {
		min-height: var(--touch);
		border: 0;
		background: transparent;
		color: inherit;
		font-weight: var(--strong);
		text-decoration: underline;
	}

	.notices button:focus-visible {
		outline-color: var(--on-panel);
	}

	h2 {
		margin-bottom: var(--space-3);
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.floors + section {
		margin-top: var(--space-6);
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

		.floors {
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
