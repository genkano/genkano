<script lang="ts">
	interface Props {
		label: string;
		/** De 0 à 100. */
		value: number;
	}

	let { label, value = $bindable() }: Props = $props();

	const id = $props.id();
</script>

<div>
	<label for={id}>{label}</label>
	<output for={id}>{value === 0 ? 'Éteint' : `${value} %`}</output>
	<input {id} type="range" min="0" max="100" bind:value style:--level={value / 100} />
</div>

<style>
	div {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		align-items: end;
		padding: var(--space-5);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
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

	input {
		--thumb: 1.875rem;
		grid-column: 1 / -1;
		width: 100%;
		height: var(--touch);
		margin: var(--space-3) 0 0;
		appearance: none;
		/* Le remplissage suit le centre du curseur, qui ne va pas jusqu'aux bords. */
		--fill: calc(var(--thumb) / 2 + (100% - var(--thumb)) * var(--level));
		background: linear-gradient(to right, var(--light) var(--fill), var(--track) 0) center / 100%
			1.125rem no-repeat;
		cursor: pointer;
	}

	input:focus-visible {
		outline-color: var(--on-panel);
	}

	input::-webkit-slider-thumb {
		width: var(--thumb);
		height: var(--thumb);
		border: 0;
		border-radius: var(--round);
		appearance: none;
		background: var(--on-panel);
	}

	input::-moz-range-thumb {
		width: var(--thumb);
		height: var(--thumb);
		border: 0;
		border-radius: var(--round);
		background: var(--on-panel);
	}
</style>
