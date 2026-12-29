<script lang="ts">
	interface Props {
		label: string;
		value: number;
		/** La valeur en toutes lettres, affichée et lue à voix haute. */
		text: string;
		min?: number;
		max?: number;
		disabled?: boolean;
		/** `level` remplit la barre. Les autres montrent les couleurs à choisir. */
		tint?: 'level' | 'white' | 'hue' | 'light' | 'strength';
		onchange: (value: number) => void;
	}

	let {
		label,
		value,
		text,
		min = 0,
		max = 100,
		disabled = false,
		tint = 'level',
		onchange
	}: Props = $props();

	const id = $props.id();
</script>

<div class={tint}>
	<label for={id}>{label}</label>
	<output for={id}>{text}</output>
	<input
		{id}
		type="range"
		{min}
		{max}
		{value}
		{disabled}
		aria-valuetext={text}
		oninput={(event) => onchange(event.currentTarget.valueAsNumber)}
		style:--level={(value - min) / (max - min)}
	/>
</div>

<style>
	div {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		align-items: end;
	}

	label {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	output {
		font-size: var(--text-display);
		font-weight: var(--bold);
		font-variant-numeric: tabular-nums;
		line-height: 1;
	}

	div:not(.level) output {
		font-size: var(--text-l);
		line-height: inherit;
	}

	input {
		--thumb: 1.875rem;
		/* Le remplissage suit le centre du curseur, qui ne va pas jusqu'aux bords. */
		--fill: calc(var(--thumb) / 2 + (100% - var(--thumb)) * var(--level));
		--bar: linear-gradient(to right, var(--light) var(--fill), var(--track) 0);
		grid-column: 1 / -1;
		width: 100%;
		height: var(--touch);
		margin: var(--space-2) 0 0;
		appearance: none;
		background: var(--bar) center / 100% 1.125rem no-repeat;
		cursor: pointer;
		/* Le doigt règle la valeur sans faire défiler la page de côté. */
		touch-action: pan-y;
	}

	.white input {
		--bar: linear-gradient(to right, var(--white-warm), var(--white-cool));
	}

	.hue input {
		--bar: var(--hues);
	}

	.light input {
		--bar: var(--lights);
	}

	.strength input {
		--bar: var(--strengths);
	}

	input:disabled {
		opacity: 0.55;
		cursor: default;
	}

	input:focus-visible {
		outline-color: var(--on-panel);
	}

	input::-webkit-slider-thumb {
		width: var(--thumb);
		height: var(--thumb);
		border: var(--line) solid var(--panel);
		border-radius: var(--round);
		appearance: none;
		background: var(--on-panel);
	}

	input::-moz-range-thumb {
		width: var(--thumb);
		height: var(--thumb);
		box-sizing: border-box;
		border: var(--line) solid var(--panel);
		border-radius: var(--round);
		background: var(--on-panel);
	}
</style>
