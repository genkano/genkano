<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import type { Line } from '#lib/trace.ts';

	let { lines }: { lines: Line[] } = $props();

	const SIGNS = { true: ['✓', t('Vrai')], false: ['✕', t('Faux')], null: ['?', t('Inconnu')] };
</script>

<ul>
	{#each lines as { depth, text, held, found }, index (index)}
		{const [sign, word] = $derived(SIGNS[`${held}`])}
		<li style:--depth={depth}>
			<span class={['sign', { held }]} role="img" aria-label={word}>{sign}</span>
			<span>
				{text}{#if found}<em>{t(', valeur : {found}', { found })}</em>{:else if held === null}<em>
						{t(', valeur inconnue')}
					</em>{/if}
			</span>
		</li>
	{/each}
</ul>

<style>
	ul {
		display: grid;
		gap: var(--space-1);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: flex;
		gap: var(--space-2);
		padding-left: calc(var(--depth) * var(--space-5));
	}

	.sign {
		display: grid;
		flex: none;
		width: 1.5rem;
		height: 1.5rem;
		border: var(--hairline) solid var(--ink);
		border-radius: var(--round);
		place-items: center;
		font-size: var(--text-s);
		font-weight: var(--strong);
		line-height: 1;
	}

	.held {
		border-color: transparent;
		background: var(--light);
		color: var(--on-light);
	}

	em {
		font-style: normal;
		font-weight: var(--strong);
	}
</style>
