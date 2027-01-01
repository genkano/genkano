<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import type { Snippet } from 'svelte';
	import { Menu, MenuContent, MenuItem, MenuTrigger } from '@ui-sdk/svelte/menu';
	import { browser } from '$app/env';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { getVersions } from '#lib/versions.svelte.ts';
	import { concerns } from '#lib/health.ts';
	import { membersOf } from '#lib/live.ts';
	import { addressOf, SCREEN, screensOf, wantedScreen } from '#lib/screen.ts';
	import Icon, { type IconName } from './Icon.svelte';
	import Link from './Link.svelte';

	let { children }: { children: Snippet } = $props();

	interface Place {
		href: string;
		name: string;
		/** Le nom sous l'icône, sur un téléphone. */
		short?: string;
		icon: IconName;
		/** Les autres pages qui en font partie. */
		inside?: string[];
		badge?: number;
		/** Combien de nouvelles versions attendent. */
		news?: number;
	}

	/** Sur un téléphone, la barre garde ces pages. Les autres passent dans « Plus ». */
	const SHORT = 3;

	const connection = getConnection();
	const versions = getVersions();
	const { live, admin } = $derived(connection);
	const troubled = $derived(membersOf(live).filter((node) => concerns(node).length > 0).length);
	const screens = $derived(screensOf(live));
	const path = $derived(page.url.pathname);
	/** L'adresse complète n'existe que dans le navigateur, pas à la compilation. */
	const screen = $derived(
		browser && path === SCREEN ? addressOf(wantedScreen(page.url.searchParams)) : undefined
	);

	const places = $derived.by(() => {
		const all: (Place | false)[] = [
			{ href: '/', name: t('Maison'), icon: 'home', inside: ['/piece/', '/tableau/'] },
			live.automated && {
				href: '/automatisations/',
				name: t('Automatisations'),
				icon: 'automation',
				inside: ['/automatisation/', '/scene/', '/trace/']
			},
			admin &&
				Boolean(live.network || live.matter || live.esphome || live.linked.length) && {
					href: '/appareils/',
					name: t('Appareils'),
					icon: 'device',
					badge: troubled
				},
			...screens.map((screen) => ({
				href: addressOf(screen),
				name: screen.shipped ? said(screen.title) : screen.title,
				icon: screen.icon
			})),
			admin && { href: '/plan/', name: t('Dessiner le plan'), short: t('Dessiner'), icon: 'draw' },
			admin && {
				href: '/extensions/',
				name: t('Extensions'),
				icon: 'extension',
				inside: ['/magasin/'],
				news: versions.updates.length
			},
			connection.account !== null && { href: '/comptes/', name: t('Comptes'), icon: 'people' },
			connection.account !== null &&
				admin && { href: '/acces/', name: t('Accès à distance'), icon: 'remote' },
			connection.account !== null &&
				admin && { href: '/sauvegardes/', name: t('Sauvegardes'), icon: 'backup' },
			connection.account !== null &&
				admin && {
					href: '/mises-a-jour/',
					name: t('Mises à jour'),
					icon: 'update',
					news: Number(versions.known?.published?.newer ?? false)
				},
			admin && { href: '/journaux/', name: t('Journaux'), icon: 'log' },
			{ href: '/apparence/', name: t('Apparence'), icon: 'look', inside: ['/systeme/'] }
		];
		return all.filter((place): place is Place => place !== false);
	});
	const rest = $derived(places.slice(SHORT));
	const waiting = $derived(rest.reduce((sum, { news = 0 }) => sum + news, 0));

	const isCurrent = ({ href, inside = [] }: Place) =>
		(screen ?? path) === href || inside.some((start) => path.startsWith(start));
</script>

<div class="shell">
	<nav aria-label="Genkano">
		<p class="brand">Genkano</p>
		{#each places as place, index (place.href)}
			<Link
				class={['place', { far: index >= SHORT }]}
				href={place.href}
				aria-current={isCurrent(place) ? 'page' : undefined}
			>
				<Icon name={place.icon} />
				<span class={{ long: place.short }}>{place.name}</span>
				{#if place.short}<span class="short" aria-hidden="true">{place.short}</span>{/if}
				{#if place.badge}
					<span class="badge" aria-label={t('{badge} à surveiller', { badge: place.badge })}>
						{place.badge}
					</span>
				{:else if place.news}
					<span class="badge news" aria-label={t('nouvelle version')}>{place.news}</span>
				{/if}
			</Link>
		{/each}
		<Menu presentation="auto" onAction={(href) => goto(href)}>
			<MenuTrigger class={['place', 'more', { current: rest.some(isCurrent) }]}>
				<Icon name="more" /><span>{t('Plus')}</span>
				{#if waiting > 0}
					<span class="badge news" aria-label={t('nouvelle version')}>{waiting}</span>
				{/if}
			</MenuTrigger>
			<MenuContent class="popup">
				{#each rest as { href, name, icon } (href)}
					<MenuItem class="popup-item" value={href}>{name}<Icon name={icon} /></MenuItem>
				{/each}
			</MenuContent>
		</Menu>
		{#if live.simulated}
			<p class="simulated">{t('Maison simulée, aucun appareil réel n’est relié.')}</p>
		{/if}
	</nav>
	<div class="page">{@render children()}</div>
</div>

<style>
	nav {
		z-index: 5;
		position: fixed;
		inset: auto 0 0;
		display: flex;
		gap: var(--space-1);
		height: calc(var(--bar) + env(safe-area-inset-bottom));
		padding: var(--space-1) var(--space-2) env(safe-area-inset-bottom);
		border-top: var(--hairline) solid var(--edge);
		background: var(--paper);
	}

	.page {
		padding-bottom: calc(var(--bar) + env(safe-area-inset-bottom));
	}

	nav :global(.place) {
		position: relative;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		flex: 1 1 auto;
		gap: var(--space-1);
		min-width: 0;
		padding: 0;
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		font-size: var(--text-xs);
		line-height: 1;
		text-decoration: none;
	}

	nav :global(.place > span:not(.badge)) {
		overflow: hidden;
		max-width: 100%;
		/* Une ligne plus haute garde le bas des lettres. */
		line-height: 1.3;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	nav :global(:is(.place[aria-current], .place.current)) {
		font-weight: var(--strong);
	}

	nav :global(.place svg) {
		padding: var(--space-1) var(--space-4);
		width: calc(1.375rem + 2 * var(--space-4));
		height: calc(1.375rem + 2 * var(--space-1));
		border-radius: 1rem;
		transition: background var(--fast) var(--ease);
	}

	nav :global(:is(.place[aria-current], .place.current) svg) {
		background: var(--light);
		color: var(--on-light);
	}

	.news {
		--alarm: var(--action);
		--on-alarm: var(--on-action);
	}

	.badge {
		position: absolute;
		top: 0;
		left: calc(50% + var(--space-2));
		min-width: 1.25rem;
		padding: 0.25rem;
		border-radius: 1rem;
		background: var(--alarm);
		color: var(--on-alarm);
		font-size: var(--text-xs);
		font-weight: var(--strong);
		line-height: 1;
		text-align: center;
	}

	.brand,
	.simulated {
		display: none;
	}

	@media (max-width: 63.99rem) {
		.long {
			/* Toujours lu à voix haute. */
			position: absolute;
			clip-path: inset(50%);
		}

		nav :global(.far) {
			display: none;
		}
	}

	@media (min-width: 64rem) {
		.shell {
			display: grid;
			grid-template-columns: var(--sidebar) minmax(0, 1fr);
		}

		nav {
			position: sticky;
			top: 0;
			display: flex;
			flex-direction: column;
			gap: var(--space-1);
			height: 100dvh;
			padding: var(--space-5) var(--space-4);
			border-top: 0;
			overflow-y: auto;
			background: transparent;
		}

		.page {
			padding-bottom: 0;
		}

		.brand {
			display: block;
			padding: var(--space-1) var(--space-3) var(--space-5);
			font-size: var(--text-l);
			font-weight: var(--strong);
			letter-spacing: -0.01em;
		}

		nav :global(.place) {
			flex: none;
			flex-direction: row;
			justify-content: flex-start;
			gap: var(--space-3);
			min-height: var(--touch);
			padding: 0 var(--space-3);
			font-size: var(--text-m);
			transition: background var(--fast) var(--ease);
		}

		nav :global(.place svg),
		nav :global(.place[aria-current] svg) {
			width: 1.375rem;
			height: 1.375rem;
			padding: 0;
			background: transparent;
			color: inherit;
		}

		nav :global(.place:hover) {
			background: color-mix(in srgb, var(--ink) 6%, transparent);
		}

		nav :global(.place[aria-current]) {
			background: var(--paper);
			box-shadow: var(--raised);
		}

		.short,
		nav :global(.more) {
			display: none;
		}

		.badge {
			position: static;
			margin-left: auto;
		}

		.simulated {
			display: block;
			margin-top: auto;
			padding: var(--space-4) var(--space-3) 0;
			font-size: var(--text-s);
		}
	}
</style>
