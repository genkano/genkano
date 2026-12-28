<script lang="ts">
	interface Props {
		label: string;
		value: string;
		disabled?: boolean;
		onchange: (direction: 1 | -1) => void;
	}

	let { label, value, disabled = false, onchange }: Props = $props();
</script>

<div role="group" aria-label={label}>
	<p>{label}</p>
	<button type="button" {disabled} aria-label="Réduire" onclick={() => onchange(-1)}>−</button>
	<output>{value}</output>
	<button type="button" {disabled} aria-label="Agrandir" onclick={() => onchange(1)}>+</button>
</div>

<style>
	div {
		display: grid;
		grid-template-columns: auto 1fr auto;
		align-items: center;
		gap: var(--space-1);
	}

	p {
		grid-column: 1 / -1;
		color: var(--on-panel-quiet);
		font-size: var(--text-s);
	}

	button {
		width: var(--touch);
		height: var(--touch);
		border: 0;
		border-radius: var(--radius);
		background: var(--track);
		color: var(--on-panel);
		font-size: var(--text-l);
		font-weight: var(--bold);
	}

	button:disabled {
		opacity: 0.55;
		cursor: default;
	}

	button:focus-visible {
		outline-color: var(--on-panel);
	}

	output {
		font-variant-numeric: tabular-nums;
		font-weight: var(--strong);
		text-align: center;
		white-space: nowrap;
	}
</style>
