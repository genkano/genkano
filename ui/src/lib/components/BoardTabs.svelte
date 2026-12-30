<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import Icon from './Icon.svelte';
	import Link from './Link.svelte';

	/** Le tableau montré, ou rien pour la maison. */
	let { current }: { current?: number } = $props();

	const connection = getConnection();
	const boards = $derived(connection.boards ?? []);

	// Aussi après une coupure : un tableau partagé a pu changer.
	$effect(() => {
		if (connection.status === 'open') void connection.loadBoards();
	});
</script>

<nav aria-label={t('Tableaux')}>
	{#if boards.length > 0}
		<Link href="/" aria-current={current === undefined ? 'page' : undefined}>{t('Plan')}</Link>
		{#each boards as { id, name } (id)}
			<Link href="/tableau/?id={id}" aria-current={id === current ? 'page' : undefined}>
				{name}
			</Link>
		{/each}
	{/if}
	<Link class="new" href="/tableau/modifier/"><Icon name="plus" />{t('Nouveau tableau')}</Link>
</nav>

<style>
	nav {
		display: flex;
		gap: var(--space-1);
		margin-inline: calc(-1 * var(--space-5));
		padding: 0 var(--space-5) var(--space-1);
		overflow-x: auto;
		scrollbar-width: none;
	}

	nav :global(a) {
		display: flex;
		flex: none;
		align-items: center;
		gap: var(--space-1);
		min-height: var(--touch);
		max-width: 16rem;
		padding-inline: var(--space-4);
		overflow: hidden;
		border-radius: var(--radius);
		text-decoration: none;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	nav :global(a:hover) {
		background: var(--floor);
	}

	nav :global(a:focus-visible) {
		outline-offset: calc(var(--line) * -1);
	}

	nav :global(a[aria-current]) {
		background: var(--floor);
		color: var(--on-floor);
		font-weight: var(--strong);
	}

	nav :global(.new) {
		padding-left: var(--space-3);
	}
</style>
