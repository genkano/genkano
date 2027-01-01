<script lang="ts">
	import { goto } from '$app/navigation';
	import { several, t } from '#lib/i18n/index.ts';
	import Button from '#lib/components/Button.svelte';
	import Choice from '#lib/components/Choice.svelte';
	import Field from '#lib/components/Field.svelte';
	import Link from '#lib/components/Link.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import OfferDetails from '#lib/components/OfferDetails.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Spinner from '#lib/components/Spinner.svelte';
	import UpdateAll from '#lib/components/UpdateAll.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Offer } from '#lib/model.ts';
	import { find, offerText, onShelf, type Shelf } from '#lib/store.ts';
	import { getVersions } from '#lib/versions.svelte.ts';

	const connection = getConnection();
	const versions = getVersions();
	const { admin } = $derived(connection);

	let unread = $state(false);

	/** Le mot de la fiche. Les détails disent ce qu'il veut dire. */
	const BADGES: Record<NonNullable<Offer['badge']>, string | null> = {
		official: t('Officielle'),
		verified: t('Vérifiée'),
		checked: t('Contrôlée'),
		unknown: null
	};

	let query = $state('');
	let shelf = $state<Shelf>('all');
	const offers = $derived(versions.offers ?? []);
	const found = $derived(find(onShelf(offers, shelf), query));
	const SHELVES: { value: Shelf; name: string }[] = [
		{ value: 'all', name: t('Toutes') },
		{ value: 'new', name: t('À installer') },
		{ value: 'installed', name: t('Installées') }
	];

	/** L'extension dont les détails sont ouverts. Elle reste écrite pendant que la fenêtre se ferme. */
	let detailed = $state<string>();
	let open = $state(false);
	const shown = $derived(offers.find(({ id }) => id === detailed));

	// Ouvrir le magasin, c'est vouloir ce qu'il a maintenant.
	$effect(() => {
		if (admin) void look();
	});

	async function look() {
		try {
			await versions.loadOffers(true);
			unread = false;
		} catch {
			unread = true;
		}
	}

	async function install({ id, installed }: Offer) {
		await versions.install([id]);
		const here = location.pathname.startsWith('/magasin');
		// Son accord se donne là, en tête de liste.
		if (installed === null && here && !versions.problems[id]) await goto('/extensions/');
	}
</script>

<svelte:head><title>{t('Magasin')} · Genkano</title></svelte:head>

<main>
	<div>
		<PageHeader title={t('Magasin')}>
			{#if admin}
				<Link class="button outlined" href="/extensions/">{t('Voir ses extensions')}</Link>
			{/if}
		</PageHeader>
		<Notices />
	</div>

	{#if connection.status === 'connecting'}
		<p>{t('Connexion à la maison')}</p>
	{:else if !admin}
		<p>{t('Seul un administrateur peut gérer les extensions.')}</p>
	{:else}
		{#if unread}
			<p role="alert">
				{t(
					'Le magasin n’a pas pu être lu. Vérifie la connexion à Internet, ou réessaie plus tard.'
				)}
			</p>
		{/if}
		{#if versions.offers?.length === 0}
			<p>{t('Le magasin est vide pour cette version de Genkano.')}</p>
		{:else if versions.offers}
			<UpdateAll />
			<search>
				<Field
					type="search"
					label={t('Chercher une extension')}
					placeholder={t('Téléviseur, chauffage, Zigbee…')}
					autocomplete="off"
					enterkeyhint="search"
					required={false}
					bind:value={query}
				/>
				<Choice
					label={t('Extensions à montrer')}
					quiet
					options={SHELVES}
					value={shelf}
					onchange={(value) => (shelf = value)}
				/>
			</search>
			<p class="count" role="status">
				{several(found.length)
					? t('{count} extensions', { count: found.length })
					: t('{count} extension', { count: found.length })}
			</p>
			{#if found.length === 0}
				<div class="none">
					<p>{t('Aucune extension ne correspond.')}</p>
					<Button
						variant="outlined"
						onclick={() => {
							query = '';
							shelf = 'all';
						}}
					>
						{t('Tout montrer')}
					</Button>
				</div>
			{/if}
			<ul>
				{#each found as offer (offer.id)}
					{const name = $derived(offerText(offer, offer.name))}
					<li>
						<article>
							<div class="head">
								<div>
									<h2>
										<button
											type="button"
											aria-label={t('Détails, {name}', { name })}
											aria-haspopup="dialog"
											onclick={() => {
												detailed = offer.id;
												open = true;
											}}
										>
											{name}
										</button>
									</h2>
									{#if offer.badge && BADGES[offer.badge]}
										<p class="badge">{BADGES[offer.badge]}</p>
									{/if}
								</div>
								<div class="action">{@render action(offer)}</div>
							</div>
							<!-- Le travail en cours prend la place du texte : la fiche garde sa taille. -->
							<p class="description">
								{versions.lastWord(offer.id) ?? offerText(offer, offer.description)}
							</p>
							{#if versions.problems[offer.id]}
								<p role="alert">{versions.problems[offer.id]}</p>
							{/if}
						</article>
					</li>
				{/each}
			</ul>
		{:else if !unread}
			<p role="status"><Spinner /> {t('Lecture du magasin')}</p>
		{/if}
		{#if shown}
			<OfferDetails offer={shown} bind:open>
				{#if versions.problems[shown.id]}<p role="alert">{versions.problems[shown.id]}</p>{/if}
				{@render action(shown)}
			</OfferDetails>
		{/if}
	{/if}
</main>

{#snippet action(offer: Offer)}
	{const name = $derived(offerText(offer, offer.name))}
	{const stage = $derived(versions.stageOf(offer.id))}
	{#if stage === 'waiting'}
		<span>{t('En attente')}</span>
	{:else if stage === 'done'}
		<strong>{t('Installée')}</strong>
	{:else if offer.newer}
		<Button
			aria-label={stage
				? t('Mise à jour de {name}', { name })
				: t('Mettre à jour {name}', { name })}
			confirm={t('Mettre à jour l’extension {name} depuis le magasin.', { name })}
			aria-busy={stage === 'running'}
			disabled={versions.work !== undefined}
			onclick={() => install(offer)}
		>
			{#if stage}<Spinner />{t('Mise à jour')}{:else}{t('Mettre à jour')}{/if}
		</Button>
	{:else if offer.installed !== null}
		<strong>{t('Installée')}</strong>
	{:else if offer.shipped}
		<span>{t('Livrée avec Genkano')}</span>
	{:else}
		<Button
			aria-label={stage ? t('Installation de {name}', { name }) : t('Installer {name}', { name })}
			confirm={t(
				'Installer l’extension {name} depuis le magasin. Elle attendra encore un accord avant de démarrer.',
				{ name }
			)}
			aria-busy={stage === 'running'}
			disabled={versions.work !== undefined}
			onclick={() => install(offer)}
		>
			{#if stage}<Spinner />{t('Installation')}{:else}{t('Installer')}{/if}
		</Button>
	{/if}
{/snippet}

<style>
	main {
		display: grid;
		gap: var(--space-4);
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}

	search {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		align-items: end;
		gap: var(--space-4);
	}

	@media (max-width: 47.99rem) {
		search {
			grid-template-columns: minmax(0, 1fr);
			gap: var(--space-3);
		}
	}

	.count,
	.badge {
		font-size: var(--text-s);
	}

	.none {
		display: grid;
		justify-items: start;
		gap: var(--space-4);
	}

	ul {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 17rem), 1fr));
		gap: var(--space-4);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	article {
		position: relative;
		display: grid;
		align-content: start;
		gap: var(--space-2);
		height: 100%;
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
		overflow-wrap: anywhere;
	}

	.head {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-3);
		min-height: var(--touch);
	}

	h2 {
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	h2 button {
		padding: 0;
		border: 0;
		background: none;
		color: inherit;
		font: inherit;
		text-align: start;
		cursor: pointer;
	}

	/* Toute la fiche ouvre les détails, sauf son bouton. */
	h2 button::after {
		content: '';
		position: absolute;
		inset: 0;
		border-radius: var(--radius-large);
	}

	h2 button:hover::after {
		background: color-mix(in srgb, currentColor 5%, transparent);
	}

	h2 button:focus-visible {
		outline: none;
	}

	h2 button:focus-visible::after {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	.action {
		z-index: 1;
		flex: none;
		max-width: 50%;
		font-size: var(--text-s);
		text-align: end;
	}

	/* Les détails ont le texte entier. */
	.description {
		display: -webkit-box;
		overflow: hidden;
		height: fit-content;
		-webkit-box-orient: vertical;
		font-size: var(--text-s);
		-webkit-line-clamp: 2;
		line-clamp: 2;
	}

	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
