<script lang="ts">
	import { CurveReader } from '#lib/curve.svelte.ts';
	import type { Measure } from '#lib/history.ts';
	import type { Period } from '#lib/model.ts';
	import CurveView from './CurveView.svelte';

	let { measures }: { measures: Measure[] } = $props();

	const PERIODS: [Period, string][] = [
		['day', 'Jour'],
		['week', 'Semaine'],
		['month', 'Mois']
	];
	let period = $state<Period>('day');
	let chosen = $state<string>();
	const measure = $derived(measures.find(({ key }) => key === chosen) ?? measures[0]);
	const reader = new CurveReader(() => ({ measure, period }));
</script>

<section aria-labelledby="history">
	<h2 id="history">Historique</h2>
	<div class="filters">
		<fieldset>
			<legend>Durée</legend>
			{#each PERIODS as [value, name] (value)}
				<label><input type="radio" name="period" {value} bind:group={period} />{name}</label>
			{/each}
		</fieldset>
		<select
			aria-label="Mesure"
			bind:value={() => measure.key, (key: string) => (chosen = key)}
			disabled={measures.length === 1}
		>
			{#each measures as { key, label } (key)}<option value={key}>{label}</option>{/each}
		</select>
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
		flex-wrap: wrap;
		gap: var(--space-3);
	}

	fieldset {
		display: flex;
		gap: var(--space-2);
		margin: 0;
		padding: 0;
		border: 0;
	}

	legend {
		position: absolute;
		overflow: hidden;
		width: 1px;
		height: 1px;
		clip-path: inset(50%);
	}

	label,
	select {
		min-height: var(--touch);
		padding-inline: var(--space-4);
		border: var(--line) solid var(--ink);
		border-radius: var(--radius);
		font-weight: var(--strong);
	}

	label {
		display: grid;
		place-items: center;
		cursor: pointer;
	}

	label:has(:checked) {
		background: var(--ink);
		color: var(--ground);
	}

	label:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	fieldset input {
		position: absolute;
		opacity: 0;
	}

	select {
		max-width: 100%;
		background: var(--ground);
		color: inherit;
		font: inherit;
		font-weight: var(--strong);
	}

	select:disabled {
		opacity: 1;
	}
</style>
