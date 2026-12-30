<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { amount } from '#lib/format.ts';
	import type { Share, Unit } from '#lib/model.ts';
	import Button from './Button.svelte';

	/** Au-delà, la liste se déplie. */
	const FIRST = 8;

	/** De la plus grande part à la plus petite. */
	let { unit, shares }: { unit: Unit; shares: Share[] } = $props();

	let open = $state(false);
	const total = $derived(shares.reduce((sum, { value }) => sum + value, 0));
	const part = (value: number, whole: number) => (whole > 0 ? (value / whole) * 100 : 0);
</script>

<ol>
	{#each open ? shares : shares.slice(0, FIRST) as { name, detail, value }, index (index)}
		<li>
			<span class="name">
				{name}{#if detail}<small>{detail}</small>{/if}
			</span>
			<span class="amount">
				{amount(unit, value)}<small>
					{t('{value} %', { value: Math.round(part(value, total)) }).replace(' ', '\u00a0')}
				</small>
			</span>
			<span class="gauge" aria-hidden="true">
				<span style:width="{part(value, shares[0].value)}%"></span>
			</span>
		</li>
	{/each}
</ol>
{#if shares.length > FIRST}
	<Button variant="plain" aria-expanded={open} onclick={() => (open = !open)}>
		{open ? t('Voir moins') : t('Voir les {length}', { length: shares.length })}
	</Button>
{/if}

<style>
	ol {
		display: grid;
		gap: var(--space-4);
		margin: var(--space-3) 0 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		gap: var(--space-1) var(--space-3);
	}

	small {
		margin-left: var(--space-2);
		font-size: var(--text-s);
	}

	.name {
		overflow-wrap: anywhere;
	}

	.amount {
		font-variant-numeric: tabular-nums;
	}

	.amount small {
		display: inline-block;
		min-width: 2.5rem;
		text-align: end;
	}

	.gauge {
		grid-column: 1 / -1;
		overflow: hidden;
		height: var(--gauge);
		border-radius: var(--radius);
		background: color-mix(in srgb, var(--ink) 10%, transparent);
	}

	.gauge span {
		display: block;
		height: 100%;
		border-radius: inherit;
		background: var(--used);
	}
</style>
