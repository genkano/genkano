<script lang="ts">
	import { read, upload } from '#lib/api.ts';
	import ExtensionCard from '#lib/components/ExtensionCard.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Extension } from '#lib/model.ts';

	/** Une extension peut tomber ou démarrer sans aucun geste. */
	const REFRESH = 2000;

	const connection = getConnection();
	const { live, admin } = $derived(connection);

	let extensions = $state.raw<Extension[]>();
	let busy = $state(false);
	let problem = $state<string | null>(null);
	let unread = $state(false);

	// Celles qui attendent un accord passent devant.
	const sorted = $derived(
		extensions?.toSorted(
			(a, b) =>
				Number(b.status === 'to_accept') - Number(a.status === 'to_accept') ||
				a.name.localeCompare(b.name, 'fr')
		)
	);

	$effect(() => {
		if (!admin) return;
		void load();
		const timer = setInterval(load, REFRESH);
		return () => clearInterval(timer);
	});

	/** Le numéro de la dernière lecture : une réponse en retard ne remplace pas une plus récente. */
	let latest = 0;
	async function load() {
		const turn = ++latest;
		try {
			const known = await read<Extension[]>('extensions');
			if (turn !== latest) return;
			extensions = known;
			unread = false;
		} catch {
			unread = turn === latest;
		}
	}

	async function install(input: HTMLInputElement) {
		const file = input.files?.[0];
		// Le même fichier peut être choisi de nouveau.
		input.value = '';
		if (!file || busy) return;
		busy = true;
		problem = null;
		problem = await upload('extensions', file);
		await load();
		busy = false;
	}
</script>

<svelte:head><title>Extensions · Rusty Home</title></svelte:head>

<main>
	<div>
		<header>
			<a href="/" aria-label="Retour à la maison"><Icon name="back" /></a>
			<h1>Extensions</h1>
		</header>
		<Notices />
	</div>

	{#if connection.status === 'connecting'}
		<p>Connexion à la maison</p>
	{:else if !admin}
		<p>Seul un administrateur peut gérer les extensions.</p>
	{:else}
		<section class="install" aria-label="Installer une extension">
			<p>
				Une extension ajoute une fonction à la maison. Elle ne fait que ce que tu acceptes, et rien
				avant ton accord. N’installe que celles dont tu connais l’auteur.
			</p>
			<label class={{ busy }}>
				<input
					type="file"
					accept=".wasm,application/wasm"
					disabled={busy}
					onchange={(event) => install(event.currentTarget)}
				/>
				{busy ? 'Installation en cours' : 'Installer ou mettre à jour depuis un fichier'}
			</label>
			{#if problem}<p role="alert">{problem}</p>{/if}
		</section>

		{#if unread}<p role="alert">La liste des extensions n’a pas pu être lue.</p>{/if}
		{#if sorted?.length === 0}
			<p>Aucune extension n’est installée.</p>
		{:else if sorted}
			<ul>
				{#each sorted as extension (extension.id)}
					<li><ExtensionCard {extension} home={live.home} onchange={load} /></li>
				{/each}
			</ul>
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
		margin-bottom: var(--space-4);
	}

	header a {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-3));
		place-items: center;
	}

	.install {
		display: grid;
		justify-items: start;
		gap: var(--space-4);
	}

	label {
		display: grid;
		min-height: calc(var(--touch) + var(--space-2));
		padding: var(--space-2) var(--space-5);
		border-radius: var(--radius);
		align-items: center;
		background: var(--action);
		color: var(--on-action);
		font-weight: var(--strong);
		cursor: pointer;
	}

	label:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	.busy {
		cursor: default;
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	input {
		position: absolute;
		opacity: 0;
		pointer-events: none;
	}

	[role='alert'] {
		font-weight: var(--strong);
	}

	ul {
		display: grid;
		gap: var(--space-4);
		margin: 0;
		padding: 0;
		list-style: none;
	}
</style>
