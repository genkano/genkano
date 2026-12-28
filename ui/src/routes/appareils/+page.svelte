<script lang="ts">
	import { request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import MatterForm from '#lib/components/MatterForm.svelte';
	import NodeRow from '#lib/components/NodeRow.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { concerns } from '#lib/health.ts';
	import { membersOf, type Member } from '#lib/live.ts';

	const connection = getConnection();
	const { live, ready, admin } = $derived(connection);
	const network = $derived(live.network);
	const matter = $derived(live.matter);
	const members = $derived(membersOf(live));
	const usable = (source: Member['source']) => ready && !live.offline.includes(source);

	let now = $state(Date.now());
	const left = $derived(
		network?.openUntil ? Math.max(Math.ceil((network.openUntil - now) / 1000), 0) : 0
	);
	const open = $derived(left > 0);

	/** La personne ajoute un appareil Matter. */
	let pairing = $state(false);

	/** Les appareils déjà présents quand l'ajout commence. Les autres sont nouveaux. */
	let known = $state.raw<Set<string>>();
	let busy = $state(false);
	let problem = $state<string | null>(null);

	const present = () => new Set(members.map(({ key }) => key));
	const byName = (a: Member, b: Member) => a.name.localeCompare(b.name, 'fr', { numeric: true });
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
	{:else if !network && !matter}
		<p>La maison simulée n’a pas d’appareil réel.</p>
	{:else}
		<section class={['add', { open }]} aria-label="Ajouter un appareil">
			{#if pairing && matter}
				<MatterForm
					bluetooth={matter.bluetooth}
					onstart={() => (known = present())}
					onclose={() => (pairing = false)}
				/>
			{:else if open}
				<h2>Mets l’appareil en mode d’association</h2>
				<p>
					Rapproche-le du coordinateur. Il faut souvent garder son bouton appuyé 5 à 10 secondes ;
					pour une ampoule, l’allumer et l’éteindre plusieurs fois.
				</p>
				<p class="left">Réseau ouvert encore {duration(left)}</p>
				<Button
					variant="outlined"
					aria-busy={busy}
					disabled={!usable('zigbee') || busy}
					onclick={() => setOpen(false)}
				>
					Fermer le réseau
				</Button>
			{:else}
				{#if network}
					<p>
						Le réseau Zigbee s’ouvre pendant 4 minutes, le temps qu’un nouvel appareil entre.
						{#if matter}Un appareil Matter entre avec son code.{/if}
					</p>
				{/if}
				<div class="ways">
					{#if network}
						<Button
							aria-busy={busy}
							disabled={!usable('zigbee') || busy}
							onclick={() => setOpen(true)}
						>
							{matter ? 'Ajouter un appareil Zigbee' : 'Ajouter un appareil'}
						</Button>
					{/if}
					{#if matter}
						<Button disabled={!usable('matter')} onclick={() => (pairing = true)}>
							Ajouter un appareil Matter
						</Button>
					{/if}
				</div>
			{/if}
			{#if problem}<p role="alert">{problem}</p>{/if}
		</section>

		{#if fresh.length > 0}
			<section>
				<h2>{fresh.length > 1 ? 'Nouveaux appareils' : 'Nouvel appareil'}</h2>
				<ul>
					{#each fresh as node (node.key)}
						<NodeRow {node} fresh unplaced={unplaced(node)} disabled={!usable(node.source)} />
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
					{#each troubled as node (node.key)}
						<NodeRow {node} unplaced={unplaced(node)} disabled={!usable(node.source)} />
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
					{#each healthy as node (node.key)}
						<NodeRow {node} unplaced={unplaced(node)} disabled={!usable(node.source)} />
					{/each}
				</ul>
			</section>
		{/if}

		{#if network && !network.availability && network.nodes.length > 0}
			<p>
				Un appareil Zigbee muet n’est signalé qu’après 25 heures. Pour le savoir plus tôt, active «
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
