<script lang="ts">
	import { page } from '$app/state';
	import { browser } from '$app/env';
	import DevicePanel from '#lib/components/DevicePanel.svelte';
	import History from '#lib/components/History.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import RoomPlan from '#lib/components/RoomPlan.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { lampsOf } from '#lib/lighting.ts';
	import { measuresOf } from '#lib/history.ts';
	import { climateOf, controlIcon, valuesOf } from '#lib/room.ts';

	const connection = getConnection();
	const { live, status } = $derived(connection);

	// L'adresse complète n'existe que dans le navigateur, pas à la compilation.
	const id = $derived(browser ? page.url.searchParams.get('id') : null);
	const room = $derived(
		live.home.floors.flatMap(({ rooms }) => rooms).find((room) => room.id === id)
	);
	const devices = $derived(live.home.devices.filter(({ placement }) => placement?.room === id));
	const lamps = $derived(lampsOf(live).filter((lamp) => lamp.room === id));
	const climate = $derived(climateOf(live, devices));

	const measures = $derived(measuresOf(devices));

	/** Un appui reçu pendant que la page est ouverte se voit un instant. */
	const opened = Date.now();
	const justPressed = (id: string) => (live.actions[id]?.at_ms ?? 0) > opened;

	let chosen = $state<string>();
	const controls = $derived(devices.filter(controlIcon));
	const sensors = $derived(devices.filter((device) => !controlIcon(device)));
	// Sans choix, la première lampe, sinon la première commande.
	const selected = $derived(
		controls.find((device) => device.id === chosen) ??
			controls.find((device) => controlIcon(device) === 'lamp') ??
			controls[0]
	);
</script>

<svelte:head><title>{room?.name ?? 'Pièce'} · Rusty Home</title></svelte:head>

<header>
	<a href="/" aria-label="Retour à la maison"><Icon name="back" /></a>
	<h1>
		{room?.name ?? (status === 'connecting' ? 'Connexion à la maison' : 'Pièce introuvable')}
	</h1>
	<p>
		{#each climate as line, index (index)}<span>{line}</span>{/each}
	</p>
</header>

<main>
	<Notices />
	{#if room && devices.length === 0}
		<p>Aucun appareil dans cette pièce. <a href="/plan/">Placer un appareil</a></p>
	{:else if room}
		<div class="columns">
			<RoomPlan
				{room}
				{devices}
				{lamps}
				{live}
				bind:selected={() => selected?.id, (id) => (chosen = id)}
			/>
			<div class="side">
				{#if selected}
					{#key selected.id}
						<DevicePanel device={selected} {connection} />
					{/key}
				{/if}
				<ul>
					{#each [...controls, ...sensors] as device (device.id)}
						{#snippet row()}
							<strong>{device.name}</strong>
							{#key live.actions[device.id]?.at_ms}
								<span class={{ pressed: justPressed(device.id) }}>{valuesOf(live, device)}</span>
							{/key}
						{/snippet}
						<li>
							{#if controlIcon(device)}
								<button
									type="button"
									aria-pressed={device.id === selected?.id}
									onclick={() => (chosen = device.id)}
								>
									{@render row()}
								</button>
							{:else}
								<div>{@render row()}</div>
							{/if}
						</li>
					{/each}
				</ul>
			</div>
			{#if measures.length > 0}
				<div class="history">
					{#key id}<History {measures} />{/key}
				</div>
			{/if}
		</div>
	{/if}
</main>

<style>
	header,
	main {
		max-width: 72rem;
		margin-inline: auto;
		padding-inline: var(--space-5);
	}

	header {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		padding-block: var(--space-4);
	}

	header a {
		display: grid;
		flex: none;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(var(--space-3) * -1);
		place-items: center;
	}

	header p {
		display: grid;
		flex: none;
		margin-left: auto;
		line-height: 1.3;
		text-align: right;
	}

	header span:first-child {
		font-weight: var(--strong);
	}

	main {
		padding-bottom: var(--space-5);
	}

	.columns {
		display: grid;
		gap: var(--space-6) var(--space-6);
	}

	.side {
		display: grid;
		gap: var(--space-4);
		align-content: start;
	}

	.history {
		min-width: 0;
	}

	ul {
		display: grid;
		gap: var(--space-2);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li > * {
		display: grid;
		width: 100%;
		min-height: var(--touch);
		padding: var(--space-2) var(--space-4);
		border: var(--line) solid transparent;
		border-radius: var(--radius);
		color: var(--on-floor);
		text-align: start;
	}

	li button {
		background: var(--floor);
	}

	li button[aria-pressed='true'] {
		border-color: var(--ink);
	}

	li span {
		font-size: var(--text-s);
	}

	.pressed {
		animation: pressed var(--waiting) var(--ease);
	}

	@keyframes pressed {
		from {
			background: var(--light);
			color: var(--on-light);
		}
	}

	@media (min-width: 48rem) {
		.columns {
			grid-template-rows: auto 1fr;
			grid-template-columns: minmax(0, 1fr) 24rem;
			align-items: start;
		}

		.side {
			grid-row: 1 / 3;
			grid-column: 2;
		}

		.history {
			grid-row: 2;
			grid-column: 1;
		}
	}
</style>
