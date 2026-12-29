<script lang="ts">
	import type { CurveReader } from '#lib/curve.svelte.ts';
	import Chart from './Chart.svelte';

	let { reader }: { reader: CurveReader } = $props();

	const { loaded, failed, address } = $derived(reader);
</script>

{#if failed}<p role="status">
		L’historique n’a pas pu être lu. Nouvel essai dans cinq minutes.
	</p>{/if}
{#if loaded}
	<div class={{ old: loaded.address !== address }}>
		{#if loaded.curve.points.length > 0}
			{#key loaded.address}
				<Chart
					label={loaded.measure.label}
					curve={loaded.curve}
					capability={loaded.measure.capability}
					period={loaded.period}
				/>
			{/key}
		{:else}
			<p>Aucune mesure pour l’instant. La première arrive cinq minutes après le démarrage.</p>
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
