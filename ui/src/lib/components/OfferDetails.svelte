<script lang="ts">
	import {
		Dialog,
		DialogBackdrop,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogTitle
	} from '@ui-sdk/svelte/dialog';
	import type { Snippet } from 'svelte';
	import { leaks, rightsOf } from '#lib/extension.ts';
	import { t } from '#lib/i18n/index.ts';
	import type { Offer } from '#lib/model.ts';
	import { offerText } from '#lib/store.ts';
	import Icon from './Icon.svelte';

	interface Props {
		offer: Offer;
		open: boolean;
		/** L'état de l'offre, ou le bouton qui l'installe. */
		children: Snippet;
	}

	let { offer, open = $bindable(), children }: Props = $props();

	/** Ce qui a été fait, pas une promesse : une relecture réduit le risque sans l'annuler. */
	const BADGES: Record<NonNullable<Offer['badge']>, string | null> = {
		official: t('Officielle : maintenue par l’équipe de Genkano.'),
		verified: t('Vérifiée : cette version a été relue par deux personnes.'),
		checked: t('Contrôlée : tests automatiques réussis, sans relecture humaine de cette version.'),
		unknown: null
	};

	const groups = $derived(rightsOf(offer));
</script>

<Dialog bind:open>
	<DialogBackdrop class="offer-veil" />
	<DialogContent class="offer-details">
		<header>
			<DialogTitle>{offerText(offer, offer.name)}</DialogTitle>
			<DialogClose class="close" aria-label={t('Fermer')}><Icon name="close" /></DialogClose>
		</header>
		{#if offer.description}
			<DialogDescription>{offerText(offer, offer.description)}</DialogDescription>
		{/if}
		{#if offer.badge && BADGES[offer.badge]}<p>{BADGES[offer.badge]}</p>{/if}
		{#if groups.length > 0}
			<section aria-label={t('Ce qu’elle demande')}>
				<h3>{t('Ce qu’elle demande')}</h3>
				{#each groups as { title, rights } (title)}
					<div>
						<h4>{title}</h4>
						<ul>
							{#each rights as { key, text, serious } (key)}
								<li class={{ serious }}>{text}</li>
							{/each}
						</ul>
					</div>
				{/each}
				{#if leaks(offer.permissions)}
					<p class="serious">{t('Ce qu’elle voit peut être envoyé à ces adresses.')}</p>
				{/if}
			</section>
		{:else}
			<p>{t('Elle ne demande aucune permission.')}</p>
		{/if}
		{#if offer.shipped && offer.installed === null}
			<p>{t('Livrée avec Genkano, pour un réseau que cette maison n’utilise pas.')}</p>
		{/if}
		{#if offer.installed === null && !offer.shipped}
			<p>{t('Une fois installée, elle ne fait rien avant que tu acceptes ce qu’elle demande.')}</p>
		{/if}
		<footer>
			<p>
				{t('Version {version}, {size} Ko.', {
					version: offer.version,
					size: Math.ceil(offer.size / 1024)
				})}
				{#if offer.newer && offer.installed}
					{t('Installée en version {installed}', { installed: offer.installed })}
				{/if}
			</p>
			{@render children()}
		</footer>
	</DialogContent>
</Dialog>

<style>
	:global(.offer-veil) {
		position: fixed;
		inset: 0;
		background: color-mix(in srgb, var(--shadow) 55%, transparent);
	}

	:global(.offer-details) {
		position: fixed;
		inset: 0;
		display: grid;
		gap: var(--space-4);
		overflow-y: auto;
		width: min(34rem, 100vw - var(--space-5));
		height: fit-content;
		max-height: calc(100dvh - var(--space-6));
		margin: auto;
		padding: var(--space-5);
		border: 0;
		border-radius: var(--radius-large);
		background: var(--paper);
		color: var(--ink);
		box-shadow: var(--floating);
		overflow-wrap: anywhere;
	}

	header,
	footer {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-3);
	}

	header :global(h2) {
		font-size: var(--text-heading);
		font-weight: var(--strong);
	}

	header :global(.close) {
		display: grid;
		flex: none;
		width: var(--touch);
		height: var(--touch);
		margin-right: calc(-1 * var(--space-2));
		padding: 0;
		border: 0;
		border-radius: var(--round);
		background: transparent;
		color: inherit;
		place-items: center;
	}

	header :global(.close:hover) {
		background: var(--floor);
	}

	footer {
		flex-wrap: wrap;
	}

	footer p {
		font-size: var(--text-s);
	}

	section {
		display: grid;
		gap: var(--space-3);
	}

	h3,
	h4 {
		margin: 0;
		padding: 0;
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	h4 {
		font-size: var(--text-s);
	}

	ul {
		display: grid;
		gap: var(--space-1);
		margin: var(--space-1) 0 0;
		padding: 0;
		list-style: none;
	}

	.serious {
		font-weight: var(--strong);
	}
</style>
