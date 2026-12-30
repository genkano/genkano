<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { amount } from '#lib/format.ts';
	import { momentOf, periodOf, runs, summarize, timeTicks, valueTicks } from '#lib/history.ts';
	import type { Curve, Unit } from '#lib/model.ts';

	interface Props {
		label: string;
		curve: Curve;
		unit: Unit;
		/** L'échelle, si elle est commune à plusieurs courbes. */
		ticks?: number[];
		/** Le moment montré par la souris, le doigt ou le clavier. */
		at?: number;
		/** Plus basse, sans le tableau des valeurs. */
		small?: boolean;
	}

	let { label, curve, unit, ticks: common, at = $bindable(), small = false }: Props = $props();

	const TOP = 16;
	const BOTTOM = 28;
	const LEFT = 64;
	const RIGHT = 8;

	let width = $state(0);
	let height = $state(0);

	const points = $derived(curve.points);
	const period = $derived(periodOf(curve));
	const ticks = $derived(common?.length ? common : valueTicks(curve, unit));
	const low = $derived(ticks[0]);
	const high = $derived(ticks[ticks.length - 1]);
	const index = $derived(points.findIndex(([start]) => start === at));
	const point = $derived(points.at(index === -1 ? points.length : index));

	const x = $derived((at_s: number) => {
		const along = (at_s - curve.start_s) / (curve.end_s - curve.start_s);
		return LEFT + Math.min(along, 1) * Math.max(width - LEFT - RIGHT, 0);
	});
	const y = $derived((value: number) => {
		const up = (value - low) / (high - low);
		return TOP + (1 - up) * Math.max(height - TOP - BOTTOM, 0);
	});

	const shapes = $derived(
		runs(curve).map((run) => {
			const place = (value: number, at_s: number) => `${x(at_s).toFixed(1)} ${y(value).toFixed(1)}`;
			const mean = run.map(([at_s, , mean]) => place(mean, at_s));
			const above = run.map(([at_s, , , high]) => place(high, at_s));
			const below = run.map(([at_s, low]) => place(low, at_s)).reverse();
			return {
				// Un point seul reste visible grâce aux bouts arrondis du trait.
				line: `M${mean.join('L')}${mean.length === 1 ? 'h0' : ''}`,
				range: `M${[...above, ...below].join('L')}Z`
			};
		})
	);

	function follow(event: PointerEvent & { currentTarget: Element }) {
		const wanted = event.clientX - event.currentTarget.getBoundingClientRect().left;
		let best = 0;
		points.forEach(([at_s], index) => {
			if (Math.abs(x(at_s) - wanted) < Math.abs(x(points[best][0]) - wanted)) best = index;
		});
		at = points[best][0];
	}

	function read([at_s, , mean]: Curve['points'][number]) {
		return `${momentOf(at_s, period)}, ${amount(unit, mean)}`;
	}
</script>

<p class="reading">
	{#if point}
		<strong>{amount(unit, point[2])}</strong>
		{momentOf(point[0], period)}{point[1] === point[3]
			? ''
			: t(', de {amount} à {amount2}', {
					amount: amount(unit, point[1]),
					amount2: amount(unit, point[3])
				})}
	{:else}
		{summarize(curve, unit)}
	{/if}
</p>

<div class={['chart', { small }]} bind:clientWidth={width} bind:clientHeight={height}>
	<svg
		aria-hidden="true"
		onpointermove={follow}
		onpointerdown={follow}
		onpointerleave={() => (at = undefined)}
	>
		{#each ticks as value (value)}
			<line class="grid" x1={LEFT} x2={width - RIGHT} y1={y(value)} y2={y(value)} />
			<text class="value" x={LEFT - 8} y={y(value)}>{amount(unit, value)}</text>
		{/each}
		{#each timeTicks(curve) as { at_s, label } (at_s)}
			{#if x(at_s) < width - 24}
				<text class="time" x={x(at_s)} y={height - 6}>{label}</text>
			{/if}
		{/each}
		{#each shapes as { line, range }, part (part)}
			<path class="range" d={range} />
			<path class="line" d={line} />
		{/each}
		{#if point}
			<line class="cross" x1={x(point[0])} x2={x(point[0])} y1={TOP} y2={height - BOTTOM} />
			<circle cx={x(point[0])} cy={y(point[2])} r="5" />
		{/if}
	</svg>
	<input
		type="range"
		aria-label={t('Parcourir : {label}', { label })}
		aria-valuetext={read(point ?? points[points.length - 1])}
		min="0"
		max={points.length - 1}
		bind:value={() => (index === -1 ? points.length - 1 : index), (next) => (at = points[next][0])}
		onfocus={() => (at ??= points[points.length - 1][0])}
		onblur={() => (at = undefined)}
	/>
</div>

{#if !small}<details>
		<summary>{t('Voir les valeurs')}</summary>
		<div class="table">
			<table>
				<thead>
					<tr>
						<th>{t('Moment')}</th><th>{t('Moyenne')}</th><th>{t('Minimum')}</th><th>
							{t('Maximum')}
						</th>
					</tr>
				</thead>
				<tbody>
					{#each points as [at_s, low, mean, high] (at_s)}
						<tr>
							<th>{momentOf(at_s, period)}</th>
							<td>{amount(unit, mean)}</td>
							<td>{amount(unit, low)}</td>
							<td>{amount(unit, high)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</details>{/if}

<style>
	.reading {
		min-height: var(--space-5);
	}

	.chart {
		position: relative;
		height: var(--chart);
	}

	.small {
		height: var(--chart-small);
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

	.cross {
		stroke: var(--curve);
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

	.time {
		text-anchor: middle;
	}

	.range {
		fill: var(--range);
	}

	.line {
		fill: none;
		stroke: var(--curve);
		stroke-width: var(--curve-line);
		stroke-linecap: round;
		stroke-linejoin: round;
	}

	circle {
		fill: var(--curve);
		stroke: var(--ground);
		stroke-width: var(--curve-line);
	}

	/* Le curseur sert au clavier et aux lecteurs d'écran : la courbe montre sa position. */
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

	summary {
		display: flex;
		align-items: center;
		width: fit-content;
		min-height: var(--touch);
		text-decoration: underline;
		cursor: pointer;
	}

	.table {
		overflow: auto;
		max-height: var(--chart);
	}

	table {
		width: 100%;
		border-collapse: collapse;
		font-size: var(--text-s);
		font-variant-numeric: tabular-nums;
		text-align: right;
	}

	th:first-child {
		font-weight: var(--regular);
		text-align: left;
	}

	thead th {
		position: sticky;
		top: 0;
		background: var(--ground);
		font-weight: var(--strong);
	}

	th,
	td {
		padding: var(--space-1) var(--space-2);
	}
</style>
