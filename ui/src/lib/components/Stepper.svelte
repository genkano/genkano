<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { Button } from '@ui-sdk/svelte/button';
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
		unit: 'celsius' | 'meter' | 'foot' | 'inch';
		/** Chiffres après la virgule. */
		digits?: number;
		/**
		 * Le pas des boutons, s'il est plus grand que celui de la saisie. Une valeur écrite attend
		 * alors la fin de la saisie : « 12 » ne passe pas par « 1 ».
		 */
		jump?: number;
		disabled?: boolean;
		onchange: (value: number) => void;
	}

	let {
		label,
		owner,
		value,
		min,
		max,
		step,
		unit,
		digits = 1,
		jump,
		disabled = false,
		onchange
	}: Props = $props();

	const of = (text: string) => (owner ? `${text}, ${owner}` : text);

	const change = (next: number | null) => {
		if (next !== null) onchange(next);
	};

	/** Ce que la personne écrit, tant qu'elle n'a pas fini. Ensuite, la vraie valeur revient. */
	let typed = $state<number | null>();
</script>

<div class="stepper">
	<span aria-hidden="true">{label}</span>
	<NumberInput
		value={typed === undefined ? value : typed}
		{min}
		{max}
		{step}
		{disabled}
		format={{
			style: 'unit',
			unit,
			minimumFractionDigits: Math.min(digits, 1),
			maximumFractionDigits: digits
		}}
		onValueChange={jump ? (next) => (typed = next) : change}
		onValueCommit={jump
			? (next) => {
					typed = undefined;
					change(next);
				}
			: undefined}
	>
		<NumberInputGroup class="group">
			{#if jump}
				<Button
					class="less"
					aria-label={t('Réduire, {label}', { label })}
					onclick={() => onchange(value - jump)}
				>
					−
				</Button>
				<NumberInputControl class="number" aria-label={label} />
				<Button
					class="more"
					aria-label={t('Agrandir, {label}', { label })}
					onclick={() => onchange(value + jump)}
				>
					+
				</Button>
			{:else}
				<NumberInputDecrement class="less" aria-label={of(t('Réduire'))}>−</NumberInputDecrement>
				<NumberInputControl class="number" aria-label={of(label)} />
				<NumberInputIncrement class="more" aria-label={of(t('Agrandir'))}>+</NumberInputIncrement>
			{/if}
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
