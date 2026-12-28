<script lang="ts">
	interface Props {
		label: string;
		value: number;
		min: number;
		max: number;
		step?: number;
		unit?: string;
		onchange: (value: number) => void;
	}

	let { label, value, min, max, step = 1, unit, onchange }: Props = $props();

	/** Une saisie vide ou hors limites revient à une valeur possible. */
	function change(input: HTMLInputElement) {
		const typed = input.valueAsNumber;
		const next = Number.isNaN(typed) ? value : Math.min(max, Math.max(min, typed));
		onchange(next);
		input.value = String(next);
	}
</script>

<label>
	<input
		type="number"
		inputmode={step < 1 || min < 0 ? 'text' : 'numeric'}
		aria-label={label}
		{value}
		{min}
		{max}
		step="any"
		style:--digits={String(value).length}
		onchange={(event) => change(event.currentTarget)}
	/>{#if unit}<span>{unit}</span>{/if}
</label>

<style>
	label {
		display: inline-flex;
		align-items: center;
		gap: var(--space-1);
		min-height: var(--touch);
		padding: 0 var(--space-3);
		border-bottom: var(--line) solid var(--ink);
		border-radius: var(--radius) var(--radius) 0 0;
		background: var(--paper);
		font-weight: var(--strong);
		cursor: text;
	}

	label:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	input {
		width: calc(var(--digits) * 1ch);
		min-width: 1.5ch;
		padding: 0;
		border: 0;
		outline: 0;
		appearance: textfield;
		background: transparent;
		color: inherit;
		font: inherit;
		font-variant-numeric: tabular-nums;
	}

	input:focus {
		min-width: 5ch;
	}

	input::-webkit-inner-spin-button {
		appearance: none;
	}
</style>
