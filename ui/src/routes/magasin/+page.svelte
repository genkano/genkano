<script lang="ts">
	import { goto } from '$app/navigation';
	import { LOCALE, t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import { request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Link from '#lib/components/Link.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { leaks, rightsOf } from '#lib/extension.ts';
	import type { Offer } from '#lib/model.ts';
	import { getVersions } from '#lib/versions.svelte.ts';

	const connection = getConnection();
	const versions = getVersions();
	const { admin } = $derived(connection);

	let unread = $state(false);
	/** L'extension en cours d'installation. */
	let busy = $state<string>();
	let problem = $state<{ id: string; text: string }>();

	/** Une extension livrée se lit dans la langue de l'écran, une autre comme son auteur l'écrit. */
	const text = (offer: Offer, written: string) => (offer.shipped ? said(written) : written);

	/** Ce qui a été fait, pas une promesse : une relecture réduit le risque sans l'annuler. */
	const BADGES: Record<NonNullable<Offer['badge']>, string | null> = {
		official: t('Officielle : maintenue par l’équipe de Genkano.'),
		verified: t('Vérifiée : cette version a été relue par deux personnes.'),
		checked: t('Contrôlée : tests automatiques réussis, sans relecture humaine de cette version.'),
		unknown: null
	};

	/** Ce qui reste à installer passe devant. */
	const rank = ({ installed, newer, shipped }: Offer) =>
		newer ? 0 : installed === null && !shipped ? 1 : 2;
	const sorted = $derived(
		versions.offers?.toSorted((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name, LOCALE))
	);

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
		if (busy) return;
		busy = id;
		problem = undefined;
		const refusal = await request('POST', `store/${id}`);
		await versions.loadOffers().catch(() => {});
		busy = undefined;
		if (refusal) problem = { id, text: refusal };
		// Son accord se donne là, en tête de liste.
		else if (installed === null) await goto('/extensions/');
	}
</script>

<svelte:head><title>{t('Magasin')} · Genkano</title></svelte:head>

<main>
	<div>
		<PageHeader title={t('Magasin')} />
		<Notices />
	</div>

	{#if connection.status === 'connecting'}
		<p>{t('Connexion à la maison')}</p>
	{:else if !admin}
		<p>{t('Seul un administrateur peut gérer les extensions.')}</p>
	{:else}
		<p>
			{t(
				'Les extensions publiées pour Genkano. Une extension installée ne fait rien avant que tu acceptes ce qu’elle demande.'
			)}
		</p>
		<div>
			<Link class="button outlined" href="/extensions/">{t('Voir ses extensions')}</Link>
		</div>
		{#if unread}
			<p role="alert">
				{t(
					'Le magasin n’a pas pu être lu. Vérifie la connexion à Internet, ou réessaie plus tard.'
				)}
			</p>
		{/if}
		{#if sorted?.length === 0}
			<p>{t('Le magasin est vide pour cette version de Genkano.')}</p>
		{:else if sorted}
			<ul class="offers">
				{#each sorted as offer (offer.id)}
					{const name = $derived(text(offer, offer.name))}
					{const groups = $derived(rightsOf(offer))}
					<li>
						<article>
							<h2>{name}</h2>
							{#if offer.description}<p>{text(offer, offer.description)}</p>{/if}
							{#if offer.badge && BADGES[offer.badge]}<p>{BADGES[offer.badge]}</p>{/if}
							{#if groups.length > 0}
								<details>
									<summary>{t('Ce qu’elle demande')}</summary>
									{#each groups as { title, rights } (title)}
										<h3>{title}</h3>
										<ul>
											{#each rights as { key, text, serious } (key)}
												<li class={{ serious }}>{text}</li>
											{/each}
										</ul>
									{/each}
									{#if leaks(offer.permissions)}
										<p class="serious">
											{t('Ce qu’elle voit peut être envoyé à ces adresses.')}
										</p>
									{/if}
								</details>
							{:else}
								<p>{t('Elle ne demande aucune permission.')}</p>
							{/if}
							{#if problem?.id === offer.id}<p role="alert">{problem.text}</p>{/if}
							<div class="foot">
								<p>
									{t('Version {version}, {size} Ko.', {
										version: offer.version,
										size: Math.ceil(offer.size / 1024)
									})}
									{#if offer.newer && offer.installed}
										{t('Installée en version {installed}', { installed: offer.installed })}
									{/if}
								</p>
								{#if offer.newer}
									<Button
										aria-label={t('Mettre à jour {name}', { name })}
										confirm={t('Mettre à jour l’extension {name} depuis le magasin.', { name })}
										aria-busy={busy === offer.id}
										disabled={busy !== undefined}
										onclick={() => install(offer)}
									>
										{t('Mettre à jour')}
									</Button>
								{:else if offer.installed !== null}
									<strong>{t('Installée, à jour')}</strong>
								{:else if offer.shipped}
									<p>
										{t('Livrée avec Genkano, pour un réseau que cette maison n’utilise pas.')}
									</p>
								{:else}
									<Button
										aria-label={t('Installer {name}', { name })}
										confirm={t(
											'Installer l’extension {name} depuis le magasin. Elle attendra encore un accord avant de démarrer.',
											{ name }
										)}
										aria-busy={busy === offer.id}
										disabled={busy !== undefined}
										onclick={() => install(offer)}
									>
										{t('Installer')}
									</Button>
								{/if}
							</div>
						</article>
					</li>
				{/each}
			</ul>
		{:else if !unread}
			<p>{t('Lecture du magasin')}</p>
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

	ul {
		display: grid;
		gap: var(--space-1);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	.offers {
		gap: var(--space-4);
	}

	article {
		display: grid;
		gap: var(--space-4);
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
		overflow-wrap: anywhere;
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	h3 {
		margin: var(--space-3) 0 var(--space-1);
		padding: 0;
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	summary {
		min-height: var(--touch);
		align-content: center;
		cursor: pointer;
	}

	.serious,
	[role='alert'] {
		font-weight: var(--strong);
	}

	.foot {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-3);
	}

	.foot > p:first-child {
		font-size: var(--text-s);
	}
</style>
