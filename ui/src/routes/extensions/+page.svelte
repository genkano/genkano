<script lang="ts">
	import { LOCALE, t } from '#lib/i18n/index.ts';
	import { read, upload } from '#lib/api.ts';
	import ExtensionCard from '#lib/components/ExtensionCard.svelte';
	import Link from '#lib/components/Link.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import Spinner from '#lib/components/Spinner.svelte';
	import UpdateAll from '#lib/components/UpdateAll.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Extension } from '#lib/model.ts';

	import { getVersions } from '#lib/versions.svelte.ts';

	/** Une extension peut tomber ou démarrer sans aucun geste. */
	const REFRESH = 2000;

	const connection = getConnection();
	const versions = getVersions();
	const { live, admin } = $derived(connection);
	const updates = $derived(versions.updates);

	let extensions = $state.raw<Extension[]>();
	let busy = $state(false);
	let problem = $state<string | null>(null);
	let unread = $state(false);

	// Celles qui attendent un accord passent devant.
	const sorted = $derived(
		extensions?.toSorted(
			(a, b) =>
				Number(b.status === 'to_accept') - Number(a.status === 'to_accept') ||
				a.name.localeCompare(b.name, LOCALE)
		)
	);

	$effect(() => {
		if (!admin) return;
		void versions.loadOffers().catch(() => {});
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

	/** Une version a changé : le magasin est à comparer de nouveau. */
	async function changed() {
		await Promise.all([load(), versions.loadOffers().catch(() => {})]);
	}

	async function install(input: HTMLInputElement) {
		const file = input.files?.[0];
		// Le même fichier peut être choisi de nouveau.
		input.value = '';
		if (!file || busy) return;
		busy = true;
		problem = null;
		problem = await upload('extensions', file);
		await changed();
		busy = false;
	}
</script>

<svelte:head><title>{t('Extensions')} · Genkano</title></svelte:head>

<main>
	<div>
		<PageHeader title={t('Extensions')} />
		<Notices />
	</div>

	{#if connection.status === 'connecting'}
		<p>{t('Connexion à la maison')}</p>
	{:else if !admin}
		<p>{t('Seul un administrateur peut gérer les extensions.')}</p>
	{:else}
		<section class="install" aria-label={t('Installer une extension')}>
			<p>
				{t(
					'Une extension ajoute une fonction à la maison. Elle ne fait que ce que tu acceptes, et rien avant ton accord. N’installe que celles dont tu connais l’auteur.'
				)}
			</p>
			<Link class="button filled" href="/magasin/">{t('Ouvrir le magasin')}</Link>
			<label class={{ busy }}>
				<input
					type="file"
					accept=".wasm,application/wasm"
					disabled={busy}
					onchange={(event) => install(event.currentTarget)}
				/>
				<span>
					{#if busy}
						<Spinner />
						{t('Installation en cours')}
					{:else}
						{t('Installer ou mettre à jour depuis un fichier')}
					{/if}
				</span>
			</label>
			{#if problem}<p role="alert">{problem}</p>{/if}
		</section>

		<UpdateAll onchange={changed} />

		{#if unread}<p role="alert">{t('La liste des extensions n’a pas pu être lue.')}</p>{/if}
		{#if sorted?.length === 0}
			<p>{t('Aucune extension n’est installée.')}</p>
		{:else if sorted}
			<ul>
				{#each sorted as extension (extension.id)}
					<li>
						<ExtensionCard
							{extension}
							home={live.home}
							cards={live.cards}
							update={updates.find(({ id }) => id === extension.id)}
							onchange={changed}
						/>
					</li>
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

	.install {
		display: grid;
		justify-items: start;
		gap: var(--space-4);
	}

	label {
		display: grid;
		min-height: calc(var(--touch) + var(--space-2));
		padding: var(--space-2) var(--space-5);
		border: var(--hairline) solid color-mix(in srgb, currentColor 32%, transparent);
		border-radius: var(--radius);
		align-items: center;
		font-weight: var(--strong);
		cursor: pointer;
	}

	label:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	.busy {
		cursor: default;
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
