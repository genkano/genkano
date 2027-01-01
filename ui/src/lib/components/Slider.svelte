<script lang="ts">
	import {
		Slider,
		SliderControl,
		SliderIndicator,
		SliderThumb,
		SliderTrack
	} from '@ui-sdk/svelte/slider';

	interface Props {
		label: string;
		/** L'appareil réglé, lu à voix haute quand la page en montre plusieurs. */
		owner?: string;
		value: number;
		/** La valeur en toutes lettres, affichée et lue à voix haute. */
		text: string;
		min?: number;
		max?: number;
		step?: number;
		disabled?: boolean;
		/** `level` et `plain` remplissent la barre, `plain` avec un petit texte. Les autres montrent les couleurs à choisir. */
		tint?:
			'level' | 'plain' | 'white' | 'hue' | 'light' | 'strength' | 'lamp-hue' | 'lamp-strength';
		/** La teinte que `lamp-strength` rend plus ou moins vive, en degrés. */
		hue?: number;
		onchange: (value: number) => void;
	}

	let {
		label,
		owner,
		value,
		text,
		min = 0,
		max = 100,
		step = 1,
		disabled = false,
		tint = 'level',
		hue = 0,
		onchange
	}: Props = $props();
</script>

<div class={['setting', tint]} style:--lamp-hue={hue}>
	<span class="label" aria-hidden="true">{label}</span>
	<output aria-hidden="true">{text}</output>
	<Slider
		class="slider"
		{value}
		{min}
		{max}
		{step}
		{disabled}
		format={() => text}
		thumbAlignment="edge"
		onValueChange={(next) => onchange(Number(next))}
	>
		<SliderControl class="control">
			<SliderTrack class="track">
				{#if tint === 'level' || tint === 'plain'}<SliderIndicator class="level" />{/if}
				<SliderThumb class="thumb" aria-label={owner ? `${label}, ${owner}` : label} />
			</SliderTrack>
		</SliderControl>
	</Slider>
</div>

<style>
	.setting {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		align-items: end;
		gap: var(--space-2) var(--space-3);
	}

	.label {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	output {
		font-size: var(--text-l);
		font-variant-numeric: tabular-nums;
	}

	.level output {
		font-size: var(--text-display);
		font-weight: var(--strong);
		letter-spacing: -0.03em;
		line-height: 1;
	}

	.setting :global(.slider) {
		grid-column: 1 / -1;
	}

	.setting :global(.slider[data-disabled]) {
		opacity: 0.5;
	}

	.setting :global(.control) {
		cursor: pointer;
		/* Le doigt règle la valeur sans faire défiler la page de côté. */
		touch-action: pan-y;
	}

	.setting :global(.track) {
		--thumb: 1.75rem;
		position: relative;
		height: var(--touch);
		border-radius: var(--radius);
		background: var(--track);
	}

	.setting :global(.level) {
		height: 100%;
		border-radius: var(--radius);
		background: linear-gradient(to right, var(--light), var(--glow));
	}

	.white :global(.track) {
		background: linear-gradient(to right, var(--white-warm), var(--white-cool));
	}

	.hue :global(.track) {
		background: var(--hues);
	}

	.light :global(.track) {
		background: var(--lights);
	}

	.strength :global(.track) {
		background: var(--strengths);
	}

	.lamp-hue :global(.track) {
		background: var(--lamp-hues);
	}

	.lamp-strength :global(.track) {
		background: linear-gradient(to right, var(--lamp-white), hsl(var(--lamp-hue) 100% 50%));
	}

	.setting :global(.thumb) {
		top: 50%;
		width: var(--thumb);
		height: calc(var(--touch) - var(--space-2));
		border: var(--space-1) solid transparent;
		border-radius: var(--radius);
		background: var(--lamp-on) content-box;
		translate: 0 -50%;
		transition: scale var(--fast) var(--ease);
	}

	.setting :global(.thumb::after) {
		position: absolute;
		inset: 0;
		border-radius: inherit;
		background: var(--lamp-on);
		box-shadow: 0 1px 4px color-mix(in srgb, var(--on-light) 45%, transparent);
		content: '';
	}

	.setting :global(.thumb[data-dragging]) {
		scale: 1.06;
	}

	.setting :global(.thumb:has(:focus-visible)) {
		outline: var(--line) solid currentColor;
		outline-offset: 2px;
	}
</style>
