<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { amount } from '#lib/format.ts';
	import { ticksOf } from '#lib/history.ts';
	import type { Bar, Unit } from '#lib/model.ts';

	let { label, unit, bars }: { label: string; unit: Unit; bars: Bar[] } = $props();

	const TOP = 12;
	const BOTTOM = 28;
	const LEFT = 64;

	let width = $state(0);
	let height = $state(0);
	/** La barre montrée par la souris, le doigt ou le clavier. */
	let shown = $state<number>();

	const ticks = $derived(ticksOf(0, Math.max(...bars.map(({ value }) => value)), unit));
	const top = $derived(ticks[ticks.length - 1]);
	const room = $derived(Math.max(height - TOP - BOTTOM, 0));
	const slot = $derived(Math.max(width - LEFT, 0) / bars.length);
	const y = $derived((value: number) => TOP + room * (1 - value / top));

	function follow(event: PointerEvent & { currentTarget: Element }) {
		const along = event.clientX - event.currentTarget.getBoundingClientRect().left - LEFT;
		shown = Math.min(Math.max(Math.floor(along / slot), 0), bars.length - 1);
	}

	const read = ({ name, value }: Bar) => `${name}, ${amount(unit, value)}`;
</script>

<p class="reading" aria-hidden="true">
	{#if shown === undefined}
		{t('Touche une barre pour lire sa valeur')}
	{:else}
		{bars[shown].name} <strong>{amount(unit, bars[shown].value)}</strong>
	{/if}
</p>
<div class="chart" bind:clientWidth={width} bind:clientHeight={height}>
	<svg
		aria-hidden="true"
		onpointermove={follow}
		onpointerdown={follow}
		onpointerleave={(event) => {
			// Au doigt, la valeur touchée reste affichée.
			if (event.pointerType === 'mouse') shown = undefined;
		}}
	>
		{#each ticks as value (value)}
			<line class="grid" x1={LEFT} x2={width} y1={y(value)} y2={y(value)} />
			<text class="value" x={LEFT - 8} y={y(value)}>{amount(unit, value)}</text>
		{/each}
		{#each bars as { mark }, index (index)}
			{#if mark}
				<text class="mark" x={LEFT + (index + 0.5) * slot} y={height - 6}>{mark}</text>
			{/if}
		{/each}
	</svg>
	<div class="bars" aria-hidden="true">
		{#each bars as { value }, index (index)}
			<div class={{ quiet: shown !== undefined && shown !== index }}>
				<span class={{ some: value > 0 }} style:height="{(value / top) * 100}%"></span>
			</div>
		{/each}
	</div>
	<input
		type="range"
		aria-label={t('Parcourir : {label}', { label })}
		aria-valuetext={read(bars[shown ?? 0])}
		min="0"
		max={bars.length - 1}
		bind:value={() => shown ?? 0, (index) => (shown = index)}
		onfocus={() => (shown ??= 0)}
		onblur={() => (shown = undefined)}
	/>
</div>

<style>
	.reading {
		min-height: var(--space-5);
		font-size: var(--text-s);
	}

	.chart {
		position: relative;
		height: var(--chart);
	}

	svg {
		display: block;
		width: 100%;
		height: 100%;
		touch-action: pan-y;
	}

	.grid {
		stroke: var(--grid);
		stroke-width: var(--hairline);
	}

	text {
		fill: var(--ink);
		font-size: var(--text-s);
		font-variant-numeric: tabular-nums;
	}

	.value {
		dominant-baseline: middle;
		text-anchor: end;
	}

	.mark {
		text-anchor: middle;
	}

	/* Mêmes marges que l'échelle dessinée. */
	.bars {
		position: absolute;
		inset: 12px 0 28px 64px;
		display: flex;
		pointer-events: none;
	}

	.bars div {
		display: flex;
		flex: 1;
		align-items: end;
		justify-content: center;
		min-width: 0;
		padding-inline: 1px;
	}

	.bars span {
		width: 100%;
		max-width: var(--bar-width);
		border-radius: var(--space-1) var(--space-1) 0 0;
		background: var(--used);
		transition: background var(--fast) var(--ease);
	}

	/* Opaque, pour cacher la grille. */
	.bars .quiet span {
		background: color-mix(in srgb, var(--used) 40%, var(--paper));
	}

	/* Une petite consommation ne disparaît pas. */
	.bars .some {
		min-height: var(--line);
	}

	/* Le curseur sert au clavier et aux lecteurs d'écran : la barre montre sa position. */
	input {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		margin: 0;
		opacity: 0;
		pointer-events: none;
	}

	.chart:has(input:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}
</style>
