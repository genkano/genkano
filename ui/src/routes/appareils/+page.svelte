<script lang="ts">
	import { LOCALE, several, t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Link from '#lib/components/Link.svelte';
	import DeviceList from '#lib/components/DeviceList.svelte';
	import EsphomeForm from '#lib/components/EsphomeForm.svelte';
	import MatterForm from '#lib/components/MatterForm.svelte';
	import NodeRow from '#lib/components/NodeRow.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PeerForm from '#lib/components/PeerForm.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { concerns } from '#lib/health.ts';
	import { rankOf } from '#lib/room.ts';
	import { membersOf, shownOf, type Member } from '#lib/live.ts';

	const connection = getConnection();
	const { live, ready, admin } = $derived(connection);
	const network = $derived(live.network);
	const matter = $derived(live.matter);
	const esphome = $derived(live.esphome);
	const linked = $derived(live.linked);
	const members = $derived(membersOf(live));
	/** Ceux qu'une extension apporte d'elle-même, comme d'un compte en ligne. */
	const brought = $derived.by(() => {
		const joined = new Set(members.flatMap(({ devices }) => devices));
		return shownOf(live)
			.filter(({ id }) => !joined.has(id))
			.sort(
				(a, b) =>
					rankOf(live, a) - rankOf(live, b) ||
					a.name.localeCompare(b.name, LOCALE, { numeric: true })
			);
	});
	const usable = (source: Member['source']) =>
		ready && (source === 'linked' || !live.offline.includes(source));

	let now = $state(Date.now());
	const left = $derived(
		network?.openUntil ? Math.max(Math.ceil((network.openUntil - now) / 1000), 0) : 0
	);
	const open = $derived(left > 0);

	/** La personne ajoute un appareil Matter, ESPHome, ou celui d'une extension. */
	let pairing = $state<'matter' | 'esphome' | { extension: string }>();
	const linking = $derived.by(() => {
		const wanted = typeof pairing === 'object' ? pairing.extension : undefined;
		return linked.find(({ extension }) => extension === wanted);
	});

	/** Les appareils déjà présents quand l'ajout commence. Les autres sont nouveaux. */
	let known = $state.raw<Set<string>>();
	let busy = $state(false);
	let problem = $state<string | null>(null);

	const present = () => new Set(members.map(({ key }) => key));
	const byName = (a: Member, b: Member) => a.name.localeCompare(b.name, LOCALE, { numeric: true });
	const isNew = (node: Member) => known !== undefined && !known.has(node.key);
	const fresh = $derived(members.filter(isNew));
	const others = $derived(members.filter((node) => !isNew(node)).sort(byName));
	const troubled = $derived(others.filter((node) => concerns(node).length > 0));
	const healthy = $derived(others.filter((node) => concerns(node).length === 0));

	$effect(() => {
		if (!network?.openUntil) return;
		now = Date.now();
		const timer = setInterval(() => (now = Date.now()), 1000);
		return () => clearInterval(timer);
	});

	// Le réseau a pu être ouvert depuis un autre écran.
	$effect(() => {
		if (open) known ??= present();
	});

	async function setOpen(wanted: boolean) {
		if (wanted) known = present();
		busy = true;
		problem = await request('PUT', 'network', { open: wanted });
		busy = false;
	}

	const unplaced = ({ devices }: Member) =>
		live.home.devices.some(
			({ id, hidden, placement }) => !placement && !hidden && devices.includes(id)
		);
	/** Rien de ce qu'il apporte ne se voit sur les écrans. */
	const hidden = ({ devices }: Member) => {
		const own = live.home.devices.filter(({ id }) => devices.includes(id));
		return own.length > 0 && own.every(({ hidden }) => hidden);
	};
	const duration = (seconds: number) =>
		seconds >= 60
			? t('{value} min {value2} s', { value: Math.floor(seconds / 60), value2: seconds % 60 })
			: `${seconds} s`;
</script>

<svelte:head><title>{t('Appareils')} · Genkano</title></svelte:head>

<main>
	<PageHeader title={t('Appareils')}>
		{#if admin && live.home.devices.length > 0}
			<Link class="button outlined" href="/appareils/affiches/">
				{t('Choisir les appareils affichés')}
			</Link>
		{/if}
	</PageHeader>
	<Notices />

	{#if connection.status === 'connecting'}
		<p>{t('Connexion à la maison')}</p>
	{:else if !admin}
		<p>{t('Seul un administrateur peut gérer les appareils.')}</p>
	{:else if !network && !matter && !esphome && linked.length === 0 && live.simulated}
		<p>{t('La maison simulée n’a pas d’appareil réel.')}</p>
	{:else}
		<section class={['add', { open }]} aria-label={t('Ajouter un appareil')}>
			{#if pairing === 'matter' && matter}
				<MatterForm
					bluetooth={matter.bluetooth}
					onstart={() => (known = present())}
					onclose={() => (pairing = undefined)}
				/>
			{:else if pairing === 'esphome' && esphome}
				<EsphomeForm
					known={esphome.nodes.map(({ address }) => address)}
					onstart={() => (known = present())}
					onclose={() => (pairing = undefined)}
				/>
			{:else if linking}
				{#key linking.extension}
					<PeerForm
						extension={linking.extension}
						consent={linking.consent}
						bluetooth={linking.bluetooth === true}
						name={linking.name}
						onstart={() => (known = present())}
						onclose={() => (pairing = undefined)}
					/>
				{/key}
			{:else if open}
				<h2>{t('Mets l’appareil en mode d’association')}</h2>
				<p>
					{t(
						'Rapproche-le du coordinateur. Il faut souvent garder son bouton appuyé 5 à 10 secondes ; pour une ampoule, l’allumer et l’éteindre plusieurs fois.'
					)}
				</p>
				<p>
					{t(
						'S’il sert déjà dans une autre maison connectée, comme Home Assistant, retire-le d’abord là-bas : il ne peut être que dans un seul réseau.'
					)}
				</p>
				<p class="left">{t('Réseau ouvert encore {duration}', { duration: duration(left) })}</p>
				<Button
					variant="outlined"
					aria-busy={busy}
					disabled={!usable('zigbee') || busy}
					onclick={() => setOpen(false)}
				>
					{t('Fermer le réseau')}
				</Button>
			{:else}
				{#if network}
					<p>
						{t('Le réseau Zigbee s’ouvre pendant 4 minutes, le temps qu’un nouvel appareil entre.')}
						{#if matter}{t('Un appareil Matter entre avec son code.')}{/if}
					</p>
				{/if}
				<div class="ways">
					{#if network}
						<Button
							confirm={t(
								'Ouvrir le réseau Zigbee pendant 4 minutes. Un nouvel appareil pourra y entrer.'
							)}
							aria-busy={busy}
							disabled={!usable('zigbee') || busy}
							onclick={() => setOpen(true)}
						>
							{matter || esphome || linked.length > 0
								? t('Ajouter un appareil Zigbee')
								: t('Ajouter un appareil')}
						</Button>
					{/if}
					{#if matter}
						<Button disabled={!usable('matter')} onclick={() => (pairing = 'matter')}>
							{t('Ajouter un appareil Matter')}
						</Button>
					{/if}
					{#if esphome}
						<Button disabled={!ready} onclick={() => (pairing = 'esphome')}>
							{t('Ajouter un appareil ESPHome')}
						</Button>
					{/if}
					{#each linked as { extension, name } (extension)}
						<Button disabled={!ready} onclick={() => (pairing = { extension })}>
							{t('Ajouter un appareil {name}', { name })}
						</Button>
					{/each}
				</div>
				<p>
					{t('D’autres marques se relient par une extension.')}
					<a href="/extensions/">{t('Voir les extensions')}</a>
				</p>
			{/if}
			{#if problem}<p role="alert">{problem}</p>{/if}
		</section>

		{#if fresh.length > 0}
			<section>
				<h2>{fresh.length > 1 ? t('Nouveaux appareils') : t('Nouvel appareil')}</h2>
				<ul>
					{#each fresh as node (node.key)}
						<NodeRow
							{node}
							fresh
							hidden={hidden(node)}
							unplaced={unplaced(node)}
							disabled={!usable(node.source)}
						/>
					{/each}
				</ul>
			</section>
		{/if}

		{#if troubled.length > 0}
			<section>
				<h2>
					{t('{length} {value} à surveiller', {
						length: troubled.length,
						value: troubled.length > 1 ? t('appareils') : t('appareil')
					})}
				</h2>
				<ul>
					{#each troubled as node (node.key)}
						<NodeRow
							{node}
							hidden={hidden(node)}
							unplaced={unplaced(node)}
							disabled={!usable(node.source)}
						/>
					{/each}
				</ul>
			</section>
		{/if}

		{#if healthy.length > 0}
			<section>
				<h2>
					{healthy.length}
					{several(healthy.length) ? t('appareils en bonne santé') : t('appareil en bonne santé')}
				</h2>
				<ul>
					{#each healthy as node (node.key)}
						<NodeRow
							{node}
							hidden={hidden(node)}
							unplaced={unplaced(node)}
							disabled={!usable(node.source)}
						/>
					{/each}
				</ul>
			</section>
		{/if}

		{#if brought.length > 0}
			<section>
				<h2 id="brought">{t('Apportés par une extension')}</h2>
				<p>
					{t('Ils s’ajoutent et se retirent dans leur propre application.')}
					{#if brought.some(({ placement }) => !placement)}
						<a href="/plan/">{t('Placer sur le plan')}</a>
					{/if}
				</p>
				<DeviceList devices={brought} {connection} />
			</section>
		{/if}

		{#if network && !network.availability && network.nodes.length > 0}
			<p>
				{t(
					'Un appareil Zigbee muet n’est signalé qu’après 25 heures. Pour le savoir plus tôt, active « Availability » dans les réglages de Zigbee2MQTT.'
				)}
			</p>
		{/if}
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

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	section {
		display: grid;
		gap: var(--space-3);
	}

	.add {
		justify-items: start;
	}

	.ways {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	.open {
		padding: var(--space-5);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
	}

	.open :global(:focus-visible) {
		outline-color: var(--on-panel);
	}

	.left {
		font-size: var(--text-l);
		font-weight: var(--strong);
		font-variant-numeric: tabular-nums;
	}

	[role='alert'] {
		font-weight: var(--strong);
	}

	ul {
		display: grid;
		gap: var(--space-2);
		margin: 0;
		padding: 0;
		list-style: none;
	}
</style>
