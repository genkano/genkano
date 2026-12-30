<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import { canChange } from '#lib/board.ts';
	import BoardGrid from '#lib/components/BoardGrid.svelte';
	import BoardTabs from '#lib/components/BoardTabs.svelte';
	import Link from '#lib/components/Link.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	// Un lien de cette page a le dessin d'un bouton.
	import '#lib/components/Button.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Numbered, Scene } from '#lib/model.ts';

	const connection = getConnection();
	const id = $derived(browser ? Number(page.url.searchParams.get('id')) : 0);
	const board = $derived(connection.boards?.find((board) => board.id === id));

	let scenes = $state.raw<Numbered<Scene>[]>();

	$effect(() => {
		if (connection.status !== 'open') return;
		read<Numbered<Scene>[]>('scenes')
			.then((known) => (scenes = known))
			.catch(() => (scenes ??= []));
	});
</script>

<svelte:head><title>{board?.name ?? t('Tableau')} · Rusty Home</title></svelte:head>

<main>
	<PageHeader
		title={board?.name ??
			(connection.boards ? t('Tableau introuvable') : t('Connexion à la maison'))}
	>
		{#if board && canChange(board, connection.admin)}
			<Link class="button outlined" href="/tableau/modifier/?id={id}">{t('Modifier')}</Link>
		{/if}
	</PageHeader>
	<BoardTabs current={id} />
	<Notices />
	{#if board && scenes}
		{#if board.cards.length > 0}
			<BoardGrid
				cards={board.cards}
				known={{ home: connection.live.home, scenes, cards: connection.live.cards }}
			/>
		{:else}
			<p>{t('Ce tableau est vide.')}</p>
		{/if}
	{:else if connection.boards && !board}
		<p><a href="/">{t('Retour à la maison')}</a></p>
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-4);
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}
</style>
