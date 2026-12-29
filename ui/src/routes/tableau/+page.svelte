<script lang="ts">
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import { canChange } from '#lib/board.ts';
	import BoardGrid from '#lib/components/BoardGrid.svelte';
	import BoardTabs from '#lib/components/BoardTabs.svelte';
	import Notices from '#lib/components/Notices.svelte';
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

<svelte:head><title>{board?.name ?? 'Tableau'} · Rusty Home</title></svelte:head>

<header>
	<h1>
		{board?.name ?? (connection.boards ? 'Tableau introuvable' : 'Connexion à la maison')}
	</h1>
	{#if board && canChange(board, connection.admin)}
		<a href="/tableau/modifier/?id={id}">Modifier</a>
	{/if}
</header>

<BoardTabs current={id} />

<main>
	<Notices />
	{#if board && scenes}
		{#if board.cards.length > 0}
			<BoardGrid cards={board.cards} known={{ home: connection.live.home, scenes }} />
		{:else}
			<p>Ce tableau est vide.</p>
		{/if}
	{:else if connection.boards && !board}
		<p><a href="/">Retour à la maison</a></p>
	{/if}
</main>

<style>
	header,
	main {
		max-width: 64rem;
		margin-inline: auto;
		padding-inline: var(--space-5);
	}

	header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		padding-block: var(--space-5) var(--space-4);
		overflow-wrap: anywhere;
	}

	header a {
		display: grid;
		min-height: var(--touch);
		align-items: center;
		font-weight: var(--strong);
	}

	main {
		padding-bottom: var(--space-6);
	}
</style>
