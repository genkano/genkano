<script lang="ts">
	import { CurveReader } from '#lib/reader.svelte.ts';
	import type { Measure } from '#lib/history.ts';
	import { PERIODS } from '#lib/board.ts';
	import type { Period } from '#lib/model.ts';
	import Choice from './Choice.svelte';
	import CurveView from './CurveView.svelte';
	import Picker from './Picker.svelte';

	let { measures }: { measures: Measure[] } = $props();

	let period = $state<Period>('day');
	let chosen = $state<string>();
	const measure = $derived(measures.find(({ key }) => key === chosen) ?? measures[0]);
	const reader = new CurveReader(() => ({ measure, period }));
</script>

<section aria-labelledby="history">
	<h2 id="history">Historique</h2>
	<div class="filters">
		<Choice
			label="Durée"
			quiet
			options={PERIODS}
			value={period}
			onchange={(next) => (period = next)}
		/>
		<Picker
			label="Mesure"
			value={measure.key}
			options={measures.map(({ key, label }) => ({ value: key, label }))}
			disabled={measures.length === 1}
			onchange={(key) => (chosen = key)}
		/>
	</div>
	<CurveView {reader} />
</section>

<style>
	section {
		display: grid;
		gap: var(--space-4);
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.filters {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: var(--space-3);
	}
</style>
