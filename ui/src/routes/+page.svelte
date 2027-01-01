<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import BoardTabs from '#lib/components/BoardTabs.svelte';
	import Button from '#lib/components/Button.svelte';
	import Choice from '#lib/components/Choice.svelte';
	import DeviceList from '#lib/components/DeviceList.svelte';
	import FloorPlan from '#lib/components/FloorPlan.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import WallHome from '#lib/components/WallHome.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { lampsOf, litRooms, summary } from '#lib/lighting.ts';
	import { shownOf } from '#lib/live.ts';
	import { getWall } from '#lib/wall.svelte.ts';

	const connection = getConnection();
	const wall = getWall();

	const { live, status, ready } = $derived(connection);
	const floors = $derived(live.home.floors);
	const unplaced = $derived(shownOf(live).filter((device) => !device.placement));
	const lamps = $derived(lampsOf(live));

	let chosen = $state<string>();
	const shown = $derived(floors.some((floor) => floor.id === chosen) ? chosen : floors[0]?.id);

	const lit = $derived(litRooms(live));

	function turnOff() {
		for (const lamp of lamps) if (lamp.available && lamp.on) connection.power(lamp.id, false);
	}
</script>

<svelte:head><title>{t('Maison')} · Genkano</title></svelte:head>

{#if wall.settings.on}
	<WallHome />
{:else}
	<main>
		<PageHeader
			title={t('Maison')}
			text={status === 'connecting'
				? t('Connexion à la maison')
				: floors.length > 0
					? summary(lit)
					: undefined}
		>
			{#if floors.length > 0}
				<Button variant="outlined" disabled={!ready || lit === 0} onclick={turnOff}>
					{t('Tout éteindre')}
				</Button>
			{/if}
		</PageHeader>
		<BoardTabs />
		<Notices />
		{#if floors.length > 1}
			<div class="chooser">
				<Choice
					label={t('Étage affiché')}
					quiet
					options={floors.map(({ id, name }) => ({ value: id, name }))}
					value={shown}
					onchange={(id) => (chosen = id)}
				/>
			</div>
		{/if}
		{#if floors.length > 0}
			<div class="floors">
				{#each floors as floor (floor.id)}
					<div class={['floor', { hidden: floor.id !== shown }]}>
						<p class="name">{floor.name}</p>
						<FloorPlan
							{floor}
							{lamps}
							{ready}
							ontoggle={(room, on) => connection.light(room.id, on)}
						/>
					</div>
				{/each}
			</div>
		{/if}
		{#if unplaced.length > 0}
			<section>
				<h2>{t('Appareils sans place sur le plan')}</h2>
				<DeviceList devices={unplaced} {connection} />
				{#if connection.admin}
					<p class="choose">
						<a href="/appareils/affiches/">{t('Choisir les appareils affichés')}</a>
					</p>
				{/if}
			</section>
		{:else if ready && live.home.devices.length === 0}
			<p>
				{t('Aucun appareil trouvé.')}
				{#if connection.admin && (live.network || live.matter || live.esphome || live.linked.length)}
					<a href="/appareils/">{t('Ajouter un appareil')}</a>
				{:else if connection.admin}
					<a href="/extensions/">{t('Voir les extensions qui relient des appareils')}</a>
				{/if}
			</p>
		{/if}
	</main>
{/if}

<style>
	main {
		display: grid;
		gap: var(--space-4);
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}

	h2 {
		margin-bottom: var(--space-3);
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	section {
		margin-top: var(--space-5);
	}

	.choose {
		margin-top: var(--space-4);
	}

	.name {
		display: none;
		margin-bottom: var(--space-3);
		font-weight: var(--strong);
	}

	.hidden {
		display: none;
	}

	@media (min-width: 48rem) {
		.chooser {
			display: none;
		}

		.floors {
			display: grid;
			grid-template-columns: repeat(2, minmax(0, 1fr));
			gap: var(--space-5);
		}

		.floor,
		.name {
			display: block;
		}
	}
</style>
