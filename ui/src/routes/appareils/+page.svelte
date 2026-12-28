<script lang="ts">
	import { request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import NodeRow from '#lib/components/NodeRow.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { concerns } from '#lib/health.ts';
	import type { Node } from '#lib/model.ts';

	const connection = getConnection();
	const { live, ready, admin } = $derived(connection);
	const network = $derived(live.network);

	let now = $state(Date.now());
	const left = $derived(
		network?.openUntil ? Math.max(Math.ceil((network.openUntil - now) / 1000), 0) : 0
	);
	const open = $derived(left > 0);

	/** Les appareils déjà présents à l'ouverture du réseau. Les autres sont nouveaux. */
	let known = $state.raw<Set<string>>();
	let busy = $state(false);
	let problem = $state<string | null>(null);

	const byName = (a: Node, b: Node) => a.name.localeCompare(b.name, 'fr', { numeric: true });
	const isNew = (node: Node) => known !== undefined && !known.has(node.address);
	const fresh = $derived((network?.nodes ?? []).filter(isNew));
	const others = $derived((network?.nodes ?? []).filter((node) => !isNew(node)).sort(byName));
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
		if (open) known ??= new Set(network?.nodes.map(({ address }) => address));
	});

	async function setOpen(wanted: boolean) {
		if (wanted) known = new Set(network?.nodes.map(({ address }) => address));
		busy = true;
		problem = await request('PUT', 'network', { open: wanted });
		busy = false;
	}

	const unplaced = ({ devices }: Node) =>
		live.home.devices.some(({ id, placement }) => !placement && devices.includes(id));
	const duration = (seconds: number) =>
		seconds >= 60 ? `${Math.floor(seconds / 60)} min ${seconds % 60} s` : `${seconds} s`;
</script>

<svelte:head><title>Appareils · Rusty Home</title></svelte:head>

<main>
	<header>
		<a href="/" aria-label="Retour à la maison"><Icon name="back" /></a>
		<h1>Appareils</h1>
	</header>
	<Notices />

	{#if connection.status === 'connecting'}
		<p>Connexion à la maison</p>
	{:else if !admin}
		<p>Seul un administrateur peut gérer les appareils.</p>
	{:else if !network}
		<p>La maison simulée n’a pas de réseau Zigbee.</p>
	{:else}
		<section class={['add', { open }]} aria-label="Ajouter un appareil">
			{#if open}
				<h2>Mets l’appareil en mode d’association</h2>
				<p>
					Rapproche-le du coordinateur. Il faut souvent garder son bouton appuyé 5 à 10 secondes ;
					pour une ampoule, l’allumer et l’éteindre plusieurs fois.
				</p>
				<p class="left">Réseau ouvert encore {duration(left)}</p>
				<Button
					variant="outlined"
					aria-busy={busy}
					disabled={!ready || busy}
					onclick={() => setOpen(false)}
				>
					Fermer le réseau
				</Button>
			{:else}
				<p>Le réseau s’ouvre pendant 4 minutes, le temps qu’un nouvel appareil entre.</p>
				<Button aria-busy={busy} disabled={!ready || busy} onclick={() => setOpen(true)}>
					Ajouter un appareil
				</Button>
			{/if}
			{#if problem}<p role="alert">{problem}</p>{/if}
		</section>

		{#if fresh.length > 0}
			<section>
				<h2>{fresh.length > 1 ? 'Nouveaux appareils' : 'Nouvel appareil'}</h2>
				<ul>
					{#each fresh as node (node.address)}
						<NodeRow {node} fresh unplaced={unplaced(node)} disabled={!ready} />
					{/each}
				</ul>
			</section>
		{/if}

		{#if troubled.length > 0}
			<section>
				<h2>
					{troubled.length}
					{troubled.length > 1 ? 'appareils' : 'appareil'} à surveiller
				</h2>
				<ul>
					{#each troubled as node (node.address)}
						<NodeRow {node} unplaced={unplaced(node)} disabled={!ready} />
					{/each}
				</ul>
			</section>
		{/if}

		{#if healthy.length > 0}
			<section>
				<h2>
					{healthy.length}
					{healthy.length > 1 ? 'appareils en bonne santé' : 'appareil en bonne santé'}
				</h2>
				<ul>
					{#each healthy as node (node.address)}
						<NodeRow {node} unplaced={unplaced(node)} disabled={!ready} />
					{/each}
				</ul>
			</section>
		{/if}

		{#if !network.availability && others.length > 0}
			<p>
				Un appareil muet n’est signalé qu’après 25 heures. Pour le savoir plus tôt, active «
				Availability » dans les réglages de Zigbee2MQTT.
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

	header {
		display: flex;
		align-items: center;
		gap: var(--space-3);
	}

	header a {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-3));
		place-items: center;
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
