<script lang="ts" generics="Part">
	import { t } from '#lib/i18n/index.ts';
	import type { Snippet } from 'svelte';
	import Button from '#lib/components/Button.svelte';
	import Icon from '#lib/components/Icon.svelte';

	interface Props {
		parts: Part[];
		/** Le mot devant chaque ligne après la première : « ou quand », « puis ». */
		link: string;
		first?: string;
		/** Moins de lignes n'aurait pas de sens. */
		least?: number;
		/** L'ordre compte. */
		ordered?: boolean;
		part: Snippet<[number]>;
	}

	let { parts = $bindable(), link, first, least = 0, ordered = false, part }: Props = $props();

	function raise(index: number) {
		[parts[index - 1], parts[index]] = [parts[index], parts[index - 1]];
	}
</script>

<ul>
	{#each parts as _, index (index)}
		{const raisable = $derived(ordered && index > 0)}
		{const removable = $derived(parts.length > least)}
		<li style:--buttons={Number(raisable) + Number(removable)}>
			<div class="words">
				{#if index > 0}<span>{link}</span>{:else if first}<span>{first}</span>{/if}
				{@render part(index)}
			</div>
			<div class="tools">
				{#if raisable}
					<Button class="tool" aria-label={t('Avancer cette ligne')} onclick={() => raise(index)}>
						<Icon name="up" />
					</Button>
				{/if}
				{#if removable}
					<Button
						class="tool"
						aria-label={t('Retirer cette ligne')}
						onclick={() => parts.splice(index, 1)}
					>
						<Icon name="close" />
					</Button>
				{/if}
			</div>
		</li>
	{/each}
</ul>

<style>
	ul {
		display: grid;
		gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	ul:empty {
		display: none;
	}

	li {
		--tools: calc(var(--buttons) * var(--touch) + var(--space-2));
		display: flex;
		align-items: start;
		gap: var(--space-2);
	}

	.words {
		display: flex;
		flex: 1;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2);
		min-width: 0;
		min-height: var(--touch);
	}

	.tools {
		display: flex;
	}

	.tools :global(.tool) {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		padding: 0;
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		place-items: center;
	}
</style>
