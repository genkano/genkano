<script lang="ts">
	import { getConnection } from '#lib/connection.svelte.ts';

	/** Le tableau montré, ou rien pour la maison. */
	let { current }: { current?: number } = $props();

	const connection = getConnection();
	const boards = $derived(connection.boards ?? []);

	// Aussi après une coupure : un tableau partagé a pu changer.
	$effect(() => {
		if (connection.status === 'open') void connection.loadBoards();
	});
</script>

{#if boards.length > 0}
	<nav aria-label="Tableaux">
		<a href="/" aria-current={current === undefined ? 'page' : undefined}>Maison</a>
		{#each boards as { id, name } (id)}
			<a href="/tableau/?id={id}" aria-current={id === current ? 'page' : undefined}>{name}</a>
		{/each}
	</nav>
{/if}

<style>
	nav {
		display: flex;
		gap: var(--space-2);
		max-width: 64rem;
		margin-inline: auto;
		padding: var(--space-1) var(--space-5) var(--space-4);
		overflow-x: auto;
		scrollbar-width: none;
	}

	a {
		display: grid;
		flex: none;
		min-height: var(--touch);
		max-width: 16rem;
		padding-inline: var(--space-4);
		overflow: hidden;
		border-radius: var(--radius);
		align-items: center;
		background: var(--floor);
		color: var(--on-floor);
		font-weight: var(--strong);
		text-decoration: none;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	[aria-current] {
		background: var(--action);
		color: var(--on-action);
	}
</style>
