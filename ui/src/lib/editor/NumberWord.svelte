<script lang="ts">
	import { LOCALE } from '#lib/i18n/index.ts';
	import { NumberInput, NumberInputControl } from '@ui-sdk/svelte/number-input';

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

	/** Une saisie en cours. Elle ne compte qu'une fois finie : « 1 » n'est pas encore « 120 ». */
	let typed = $state<number>();
	const shown = $derived(typed ?? value);
	const digits = $derived(shown.toLocaleString(LOCALE).length);
</script>

<label class="number-word">
	<!-- Une saisie vide ou hors limites revient à une valeur possible. -->
	<NumberInput
		value={shown}
		{min}
		{max}
		{step}
		format={{ maximumFractionDigits: 2 }}
		onValueChange={(next, details) => {
			if (next === null) details.cancel();
			else typed = next;
		}}
		onValueCommit={(next) => {
			typed = undefined;
			if (next !== null) onchange(next);
		}}
	>
		<NumberInputControl class="digits" aria-label={label} style="--digits: {digits}" />
	</NumberInput>
	{#if unit}<span>{unit}</span>{/if}
</label>

<style>
	label {
		display: inline-flex;
		align-items: center;
		gap: var(--space-1);
		min-height: var(--touch);
		padding: 0 var(--space-3);
		border: var(--hairline) solid var(--edge);
		border-radius: var(--radius);
		background: var(--paper);
		font-weight: var(--strong);
		cursor: text;
	}

	label:has(:global(:focus-visible)) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	.number-word :global(.digits) {
		width: calc(var(--digits) * 1ch);
		min-width: 1.5ch;
		padding: 0;
		border: 0;
		outline: 0;
		background: transparent;
		color: inherit;
		font: inherit;
		font-variant-numeric: tabular-nums;
	}

	.number-word :global(.digits:focus) {
		min-width: 5ch;
	}
</style>
