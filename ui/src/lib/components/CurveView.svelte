<script lang="ts">
	import type { CurveReader } from '#lib/reader.svelte.ts';
	import Chart from './Chart.svelte';

	interface Props {
		reader: CurveReader;
		/** Une échelle et un moment partagés avec d'autres courbes. */
		ticks?: number[];
		at?: number;
		small?: boolean;
	}

	let { reader, ticks, at = $bindable(), small }: Props = $props();

	const { loaded, failed, address } = $derived(reader);
</script>

{#if failed}<p role="status">
		L’historique n’a pas pu être lu. Nouvel essai dans cinq minutes.
	</p>{/if}
{#if loaded}
	<div class={{ old: loaded.address !== address }}>
		{#if loaded.answer.points.length > 0}
			{#key loaded.address}
				<Chart
					label={loaded.wanted.measure.label}
					curve={loaded.answer}
					capability={loaded.wanted.measure.capability}
					period={loaded.wanted.period}
					{ticks}
					{small}
					bind:at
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
