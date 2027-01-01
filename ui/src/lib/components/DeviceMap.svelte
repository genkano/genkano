<script lang="ts">
	import { Button } from '@ui-sdk/svelte/button';
	import type { Connection } from '#lib/connection.svelte.ts';
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import { labelOf, switchFor, traceOf, zoneHere } from '#lib/map.ts';
	import type { Control, Device, DrawnMap } from '#lib/model.ts';
	import { controlIcon } from '#lib/room.ts';
	import Icon from './Icon.svelte';

	interface Props {
		device: Device;
		map: DrawnMap;
		connection: Connection;
		disabled: boolean;
	}

	/** Le plan que l'extension dessine pour son appareil. Toucher une zone la choisit. */
	let { device, map, connection, disabled }: Props = $props();

	const percent = (part: number, whole: number) => `${(part / whole) * 100}%`;
	const placed = ([x, y]: [number, number]) =>
		`--left: ${percent(x, map.width)}; --top: ${percent(y, map.height)}`;

	// Les repères bougent souvent, le dessin presque jamais.
	const drawn = $derived(
		map.zones.map((zone) => ({ zone, trace: traceOf(zone), place: placed(labelOf(zone)) }))
	);
	const zones = $derived(
		drawn.map(({ zone, ...rest }) => ({
			...rest,
			name: said(zone.name),
			control: switchFor(device, zone)
		}))
	);
	const here = $derived(zoneHere(map));
	const label = $derived(
		here
			? t('Plan de {name}, qui se trouve ici : {place}', {
					name: device.name,
					place: said(here.name)
				})
			: t('Plan de {name}', { name: device.name })
	);

	function toggle(control: Control | undefined) {
		if (control && !disabled) connection.adjust(device.id, control.id, control.value !== true);
	}
</script>

<!-- Un agent IA choisit les zones dans les réglages : le plan répète les mêmes gestes. -->
<div
	class="map"
	role="group"
	aria-label={label}
	data-agent-hidden
	style:--ratio={map.width / map.height}
>
	<svg viewBox="0 0 {map.width} {map.height}" aria-hidden="true">
		{#each zones as { trace, control }, index (index)}
			<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -- le nom de la zone est un bouton -->
			<path
				d={trace}
				class={{ chosen: control?.value === true, open: control && !disabled }}
				onclick={() => toggle(control)}
			/>
		{/each}
	</svg>
	{#each map.marks as { sign, at, heading }, index (index)}
		<span class={['mark', sign]} style={placed(at)} aria-hidden="true">
			{#if heading !== undefined}<span class="heading" style:--heading="{heading}deg"></span>{/if}
			<Icon name={sign === 'base' ? 'home' : (controlIcon(device) ?? 'device')} />
		</span>
	{/each}
	{#each zones as { name, place, control }, index (index)}
		{#if control}
			<Button
				class={['zone', { chosen: control.value === true }]}
				aria-pressed={control.value === true}
				{disabled}
				style={place}
				onclick={() => toggle(control)}
			>
				{name}
			</Button>
		{:else}
			<span class="zone" style={place}>{name}</span>
		{/if}
	{/each}
</div>

<style>
	.map {
		--mark: 1.75rem;
		position: relative;
		width: min(100%, 60dvh * var(--ratio));
		aspect-ratio: var(--ratio);
		margin-inline: auto;
	}

	svg {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		overflow: visible;
	}

	path {
		fill: var(--floor);
		fill-rule: evenodd;
		stroke: var(--on-floor);
		stroke-width: var(--hairline);
		stroke-linejoin: round;
		vector-effect: non-scaling-stroke;
		transition: fill var(--fast) var(--ease);
	}

	path.open {
		cursor: pointer;
	}

	path.chosen {
		fill: var(--light);
	}

	.map :global(.zone) {
		position: absolute;
		top: var(--top);
		left: var(--left);
		width: max-content;
		max-width: 9rem;
		padding: var(--space-1);
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		color: var(--on-floor);
		font-size: var(--text-xs);
		font-weight: var(--strong);
		line-height: 1.1;
		text-align: center;
		translate: -50% -50%;
	}

	.map :global(.zone.chosen) {
		color: var(--on-light);
	}

	.mark {
		position: absolute;
		top: var(--top);
		left: var(--left);
		display: grid;
		width: var(--mark);
		height: var(--mark);
		border-radius: var(--round);
		background: var(--paper);
		color: var(--ink);
		box-shadow: var(--raised);
		place-items: center;
		translate: -50% -50%;
		pointer-events: none;
	}

	.mark.device {
		z-index: 1;
		background: var(--action);
		color: var(--on-action);
		transition:
			top var(--waiting) linear,
			left var(--waiting) linear;
	}

	.mark :global(svg) {
		width: 1.125rem;
		height: 1.125rem;
	}

	/* Une pointe, du côté où il avance. */
	.heading {
		position: absolute;
		inset: 0;
		rotate: var(--heading);
	}

	.heading::before {
		position: absolute;
		top: calc(-1 * var(--space-1));
		left: 50%;
		width: var(--space-2);
		height: var(--space-2);
		background: var(--action);
		content: '';
		clip-path: polygon(50% 0, 100% 100%, 0 100%);
		translate: -50% 0;
	}
</style>
