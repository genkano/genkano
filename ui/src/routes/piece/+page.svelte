<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { page } from '$app/state';
	import { browser } from '$app/env';
	import Button from '#lib/components/Button.svelte';
	import DevicePanel from '#lib/components/DevicePanel.svelte';
	import History from '#lib/components/History.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import RoomPlan from '#lib/components/RoomPlan.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { pressOf } from '#lib/details.ts';
	import { lampsOf } from '#lib/lighting.ts';
	import { measuresOf } from '#lib/history.ts';
	import { shownOf } from '#lib/live.ts';
	import type { Device } from '#lib/model.ts';
	import { climateOf, controlIcon, valuesOf } from '#lib/room.ts';

	const connection = getConnection();
	const { live, status } = $derived(connection);

	// L'adresse complète n'existe que dans le navigateur, pas à la compilation.
	const id = $derived(browser ? page.url.searchParams.get('id') : null);
	const room = $derived(
		live.home.floors.flatMap(({ rooms }) => rooms).find((room) => room.id === id)
	);
	const devices = $derived(shownOf(live).filter(({ placement }) => placement?.room === id));
	const hiding = $derived(
		live.home.devices.some(({ hidden, placement }) => hidden && placement?.room === id)
	);
	const lamps = $derived(lampsOf(live).filter((lamp) => lamp.room === id));
	const climate = $derived(climateOf(live, devices));

	const measures = $derived(measuresOf(devices));

	/** Un appui reçu pendant que la page est ouverte se voit un instant. */
	const opened = Date.now();
	const justPressed = (device: Device) => (pressOf(live, device)?.at_ms ?? 0) > opened;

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

<svelte:head><title>{room?.name ?? t('Pièce')} · Genkano</title></svelte:head>

<main>
	<PageHeader
		title={room?.name ??
			(status === 'connecting' ? t('Connexion à la maison') : t('Pièce introuvable'))}
		back={{ href: '/', label: t('Retour à la maison') }}
	>
		{#each climate as line, index (index)}<span class="climate">{line}</span>{/each}
	</PageHeader>
	<Notices />
	{#if room && devices.length === 0 && hiding}
		<p>
			{t('Les appareils de cette pièce sont masqués.')}
			{#if connection.admin}
				<a href="/appareils/affiches/">{t('Choisir les appareils affichés')}</a>
			{/if}
		</p>
	{:else if room && devices.length === 0}
		<p>{t('Aucun appareil dans cette pièce.')} <a href="/plan/">{t('Placer un appareil')}</a></p>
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
						{const icon = $derived(controlIcon(device))}
						{#snippet row()}
							{#if icon}<Icon name={icon} />{/if}
							<span>
								<strong>{device.name}</strong>
								{#key pressOf(live, device)?.at_ms}
									<small class={{ pressed: justPressed(device) }}>
										{valuesOf(live, device)}
									</small>
								{/key}
							</span>
						{/snippet}
						<li>
							{#if icon}
								<Button
									class="row"
									aria-pressed={device.id === selected?.id}
									onclick={() => (chosen = device.id)}
								>
									{@render row()}
								</Button>
							{:else}
								<div class="row">{@render row()}</div>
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
	main {
		display: grid;
		gap: var(--space-4);
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}

	.climate {
		padding: var(--space-1) var(--space-3);
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
		font-size: var(--text-s);
		font-variant-numeric: tabular-nums;
	}

	.columns {
		display: grid;
		gap: var(--space-5);
	}

	.side {
		display: grid;
		gap: var(--space-4);
		align-content: start;
		min-width: 0;
	}

	.history {
		min-width: 0;
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	ul {
		display: grid;
		gap: var(--space-1);
		margin: 0;
		padding: var(--space-2);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
		list-style: none;
	}

	ul :global(.row) {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		width: 100%;
		min-height: var(--touch);
		padding: var(--space-2) var(--space-3);
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		text-align: start;
	}

	ul :global(.row svg) {
		flex: none;
	}

	ul :global(button.row:hover) {
		background: color-mix(in srgb, var(--floor) 45%, transparent);
	}

	ul :global(.row[aria-pressed='true']) {
		background: var(--floor);
		color: var(--on-floor);
	}

	strong,
	small {
		display: block;
		line-height: 1.35;
	}

	strong {
		font-weight: var(--strong);
	}

	small {
		border-radius: var(--space-1);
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
			grid-template-columns: minmax(0, 1fr) 22rem;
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
