<script lang="ts">
	import { LOCALE, several, t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Switch from '#lib/components/Switch.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { shownOf } from '#lib/live.ts';
	import type { Device } from '#lib/model.ts';
	import { controlIcon, valuesOf } from '#lib/room.ts';

	const connection = getConnection();
	const { live, status, admin } = $derived(connection);
	const devices = $derived(live.home.devices);
	const shown = $derived(shownOf(live).length);

	/** Les appareils pièce par pièce, comme sur le plan, puis ceux qui n'y sont pas. */
	const groups = $derived.by(() => {
		const sorted = [...devices].sort((a, b) =>
			a.name.localeCompare(b.name, LOCALE, { numeric: true })
		);
		const within = (room?: string) => sorted.filter(({ placement }) => placement?.room === room);
		const rooms = live.home.floors.flatMap(({ rooms }) => rooms);
		return [
			...rooms.map(({ id, name }) => ({ id, name, devices: within(id) })),
			{ id: '', name: t('Sans place sur le plan'), devices: within() }
		].filter(({ devices }) => devices.length > 0);
	});

	let problem = $state<string | null>(null);

	/** L'interrupteur suit la réponse du serveur, comme sur les autres écrans. */
	async function show(chosen: Device[], wanted: boolean) {
		const ids = chosen.map(({ id }) => id);
		problem = await request('PUT', 'devices/hidden', { devices: ids, hidden: !wanted });
	}
</script>

<svelte:head><title>{t('Appareils affichés')} · Genkano</title></svelte:head>

<main>
	<PageHeader
		title={t('Appareils affichés')}
		back={{ href: '/appareils/', label: t('Retour aux appareils') }}
		text={admin && devices.length > 0
			? several(shown)
				? t('{shown} appareils affichés sur {total}', { shown, total: devices.length })
				: t('{shown} appareil affiché sur {total}', { shown, total: devices.length })
			: undefined}
	/>
	<Notices />

	{#if status === 'connecting'}
		<p>{t('Connexion à la maison')}</p>
	{:else if !admin}
		<p>{t('Seul un administrateur peut gérer les appareils.')}</p>
	{:else if devices.length === 0}
		<p>{t('Aucun appareil trouvé.')}</p>
	{:else}
		<p>
			{t(
				'Un appareil masqué disparaît de la maison, des pièces et du plan, pour tout le monde. Il marche toujours : les automatisations s’en servent, et un détecteur donne encore l’alerte.'
			)}
		</p>
		{#if problem}<p role="alert">{problem}</p>{/if}

		{#each groups as { id, name, devices } (id)}
			{const some = $derived(devices.some(({ hidden }) => !hidden))}
			{const gesture = $derived(some ? t('Tout masquer') : t('Tout afficher'))}
			<section aria-label={name}>
				<div class="head">
					<h2>{name}</h2>
					{#if devices.length > 1}
						<Button
							variant="plain"
							aria-label="{gesture}, {name}"
							disabled={status !== 'open'}
							onclick={() => show(devices, !some)}
						>
							{gesture}
						</Button>
					{/if}
				</div>
				<ul>
					{#each devices as device (device.id)}
						<li class={{ hidden: device.hidden }}>
							<Icon name={controlIcon(device) ?? 'device'} />
							<div>
								<strong>{device.name}</strong>
								<small>{device.hidden ? t('Masqué') : valuesOf(live, device)}</small>
							</div>
							<Switch
								label={t('Afficher {name}', { name: `${device.name}, ${name}` })}
								checked={!device.hidden}
								disabled={status !== 'open'}
								onchange={(wanted) => show([device], wanted)}
							/>
						</li>
					{/each}
				</ul>
			</section>
		{/each}
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-5);
		max-width: 48rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	section {
		display: grid;
		gap: var(--space-2);
		min-width: 0;
	}

	.head {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-2);
		min-height: var(--touch);
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}

	ul {
		display: grid;
		margin: 0;
		padding: var(--space-2) var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
		list-style: none;
	}

	li {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		min-height: calc(var(--touch) + var(--space-3));
		padding-block: var(--space-2);
	}

	li + li {
		border-top: var(--hairline) solid var(--edge);
	}

	li :global(svg) {
		flex: none;
	}

	li > div {
		flex: 1;
		min-width: 0;
		overflow-wrap: anywhere;
	}

	strong,
	small {
		display: block;
		line-height: 1.35;
	}

	strong {
		font-weight: var(--strong);
	}

	.hidden strong {
		font-weight: inherit;
	}

	small {
		font-size: var(--text-s);
	}
</style>
