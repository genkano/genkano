<script lang="ts">
	import { barName, energy, markOf, type Span } from '#lib/energy.ts';
	import { roundTicks } from '#lib/history.ts';

	interface Props {
		label: string;
		span: Span;
		edges: Date[];
		/** L'énergie de chaque barre, en joules. */
		values: number[];
	}

	let { label, span, edges, values }: Props = $props();

	const TOP = 12;
	const BOTTOM = 28;
	const LEFT = 64;
	/** Une échelle au moins aussi haute, pour qu'une veille ne ressemble pas à un four. */
	const SMALLEST = 100;

	let width = $state(0);
	let height = $state(0);
	/** La barre montrée par la souris, le doigt ou le clavier. */
	let shown = $state<number>();

	// En watts-heures, pour des graduations rondes.
	const ticks = $derived(roundTicks(0, Math.max(SMALLEST, ...values.map((value) => value / 3600))));
	const room = $derived(Math.max(height - TOP - BOTTOM, 0));
	const slot = $derived(Math.max(width - LEFT, 0) / values.length);
	const y = $derived((hours: number) => TOP + room * (1 - hours / ticks[ticks.length - 1]));

	function follow(event: PointerEvent & { currentTarget: Element }) {
		const along = event.clientX - event.currentTarget.getBoundingClientRect().left - LEFT;
		shown = Math.min(Math.max(Math.floor(along / slot), 0), values.length - 1);
	}

	const read = (index: number) =>
		`${barName(span, edges[index], edges[index + 1])}, ${energy(values[index])}`;
</script>

<p class="reading" aria-hidden="true">
	{#if shown === undefined}
		Touche une barre pour lire sa valeur
	{:else}
		{barName(span, edges[shown], edges[shown + 1])} <strong>{energy(values[shown])}</strong>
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
		{#each ticks as hours (hours)}
			<line class="grid" x1={LEFT} x2={width} y1={y(hours)} y2={y(hours)} />
			<text class="value" x={LEFT - 8} y={y(hours)}>{energy(hours * 3600)}</text>
		{/each}
		{#each values as _, index (index)}
			{const mark = $derived(markOf(span, edges[index]))}
			{#if mark}
				<text class="mark" x={LEFT + (index + 0.5) * slot} y={height - 6}>{mark}</text>
			{/if}
		{/each}
	</svg>
	<div class="bars" aria-hidden="true">
		{#each values as value, index (index)}
			<div class={{ quiet: shown !== undefined && shown !== index }}>
				<span
					class={{ some: value > 0 }}
					style:height="{(value / 3600 / ticks[ticks.length - 1]) * 100}%"
				></span>
			</div>
		{/each}
	</div>
	<input
		type="range"
		aria-label="Parcourir : {label}"
		aria-valuetext={read(shown ?? 0)}
		min="0"
		max={values.length - 1}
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
