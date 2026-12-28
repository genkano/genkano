<script lang="ts">
	import { read } from '#lib/api.ts';
	import type { Measure } from '#lib/history.ts';
	import type { Curve, Period } from '#lib/model.ts';
	import Chart from './Chart.svelte';

	let { measures }: { measures: Measure[] } = $props();

	const PERIODS: [Period, string][] = [
		['day', 'Jour'],
		['week', 'Semaine'],
		['month', 'Mois']
	];
	/** Le serveur écrit une mesure toutes les cinq minutes. */
	const REFRESH = 5 * 60 * 1000;

	let period = $state<Period>('day');
	let chosen = $state<string>();
	const measure = $derived(measures.find(({ key }) => key === chosen) ?? measures[0]);
	/** Change seulement avec la courbe demandée, pas à chaque valeur reçue. */
	const address = $derived(
		`history?${new URLSearchParams({ device: measure.device, capability: measure.capability, period })}`
	);

	/** La dernière courbe reçue reste affichée pendant le chargement de la suivante. */
	let loaded = $state.raw<{ address: string; measure: Measure; period: Period; curve: Curve }>();
	let failed = $state(false);

	$effect(() => {
		const wanted = address;
		let current = true;
		const load = async () => {
			try {
				const curve = await read<Curve>(wanted);
				if (!current) return;
				loaded = { address: wanted, measure, period, curve };
				failed = false;
			} catch {
				if (current) failed = true;
			}
		};
		void load();
		const timer = setInterval(load, REFRESH);
		return () => {
			current = false;
			clearInterval(timer);
		};
	});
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
	{#if failed}<p role="status">
			L’historique n’a pas pu être lu. Nouvel essai dans cinq minutes.
		</p>{/if}
	{#if loaded}
		<div class={['content', { old: loaded.address !== address }]}>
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

	.content {
		transition: opacity var(--fast) var(--ease);
	}

	.old {
		opacity: 0.5;
	}
</style>
