<script lang="ts">
	import type { Snippet } from 'svelte';
	import Icon from './Icon.svelte';
	import Link from './Link.svelte';

	interface Props {
		title: string;
		/** La page qui mène ici, si la navigation n'y mène pas d'elle-même. */
		back?: { href: string; label: string };
		/** Une ligne sous le titre. */
		text?: string;
		/** Les gestes de la page, à droite du titre. */
		children?: Snippet;
	}

	let { title, back, text, children }: Props = $props();
</script>

<header>
	{#if back}
		<Link class="back" href={back.href} aria-label={back.label}><Icon name="back" /></Link>
	{/if}
	<div class="title">
		<h1>{title}</h1>
		{#if text}<p aria-live="polite">{text}</p>{/if}
	</div>
	{#if children}<div class="tools">{@render children()}</div>{/if}
</header>

<style>
	header {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-3) var(--space-3);
		min-height: calc(var(--touch) + var(--space-2));
	}

	.title {
		flex: 1;
		/* Un nom long se coupe seulement s'il dépasse la ligne. */
		min-width: min-content;
		overflow-wrap: break-word;
	}

	.tools {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2);
	}

	p {
		margin-top: var(--space-1);
	}

	header :global(.back) {
		display: grid;
		flex: none;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-2));
		border-radius: var(--round);
		place-items: center;
	}

	header :global(.back:hover) {
		background: var(--floor);
	}
</style>
