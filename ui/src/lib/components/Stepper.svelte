<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import {
		NumberInput,
		NumberInputControl,
		NumberInputDecrement,
		NumberInputGroup,
		NumberInputIncrement
	} from '@ui-sdk/svelte/number-input';

	interface Props {
		label: string;
		/** L'appareil réglé, lu à voix haute quand la page en montre plusieurs. */
		owner?: string;
		value: number;
		min: number;
		max: number;
		step: number;
		/** Une unité connue de `Intl.NumberFormat`. */
		unit: 'celsius' | 'meter';
		disabled?: boolean;
		onchange: (value: number) => void;
	}

	let { label, owner, value, min, max, step, unit, disabled = false, onchange }: Props = $props();

	const of = (text: string) => (owner ? `${text}, ${owner}` : text);
</script>

<div class="stepper">
	<span aria-hidden="true">{label}</span>
	<NumberInput
		{value}
		{min}
		{max}
		{step}
		{disabled}
		format={{ style: 'unit', unit, minimumFractionDigits: 1, maximumFractionDigits: 1 }}
		onValueChange={(next) => {
			if (next !== null) onchange(next);
		}}
	>
		<NumberInputGroup class="group">
			<NumberInputDecrement class="less" aria-label={of(t('Réduire'))}>−</NumberInputDecrement>
			<NumberInputControl class="number" aria-label={of(label)} />
			<NumberInputIncrement class="more" aria-label={of(t('Agrandir'))}>+</NumberInputIncrement>
		</NumberInputGroup>
	</NumberInput>
</div>

<style>
	.stepper {
		display: grid;
		gap: var(--space-1);
		min-width: 0;
	}

	span {
		color: var(--on-panel-quiet);
		font-size: var(--text-s);
	}

	.stepper :global(.group) {
		display: grid;
		grid-template-columns: var(--touch) minmax(0, 1fr) var(--touch);
		align-items: center;
		border-radius: var(--radius);
		background: var(--track);
	}

	.stepper :global(:is(.less, .more)) {
		height: var(--touch);
		padding: 0;
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.stepper :global([data-disabled]) {
		opacity: 0.5;
		cursor: default;
	}

	.stepper :global(.number) {
		width: 100%;
		min-width: 0;
		height: var(--touch);
		padding: 0;
		border: 0;
		background: transparent;
		color: inherit;
		font: var(--strong) var(--text-m) var(--font);
		font-variant-numeric: tabular-nums;
		text-align: center;
	}
</style>
