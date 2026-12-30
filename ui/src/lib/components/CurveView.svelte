<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { UNITS } from '#lib/format.ts';
	import type { CurveReader } from '#lib/reader.svelte.ts';
	import Chart from './Chart.svelte';

	let { reader }: { reader: CurveReader } = $props();

	const { loaded, failed, address } = $derived(reader);
</script>

{#if failed}<p role="status">
		{t('L’historique n’a pas pu être lu. Nouvel essai dans cinq minutes.')}
	</p>{/if}
{#if loaded}
	<div class={{ old: loaded.address !== address }}>
		{#if loaded.answer.points.length > 0}
			{#key loaded.address}
				<Chart
					label={loaded.wanted.measure.label}
					curve={loaded.answer}
					unit={UNITS[loaded.wanted.measure.capability]}
				/>
			{/key}
		{:else}
			<p>
				{t('Aucune mesure pour l’instant. La première arrive cinq minutes après le démarrage.')}
			</p>
		{/if}
	</div>
{/if}

<style>
	div {
		transition: opacity var(--fast) var(--ease);
	}

	.old {
		opacity: 0.5;
	}
</style>
