<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { FOOT, fromInches, inchesOf } from '#lib/length.ts';
	import { measure } from '#lib/lengths.svelte.ts';
	import Stepper from './Stepper.svelte';

	interface Props {
		label: string;
		/** En centimètres, comme les limites. */
		value: number;
		min: number;
		max: number;
		onchange: (value: number) => void;
	}

	/** Une longueur en mètres, ou en pieds et pouces. */
	let { label, value, min, max, onchange }: Props = $props();

	const change = (next: number) => onchange(Math.min(Math.max(Math.round(next), min), max));

	const inches = $derived(inchesOf(value));
	const feet = $derived(Math.floor(inches / FOOT));
</script>

{#if measure.lengths === 'metric'}
	<Stepper
		{label}
		value={Math.round(value) / 100}
		min={0}
		max={max / 100}
		step={0.01}
		jump={0.1}
		digits={2}
		unit="meter"
		onchange={(metres) => change(metres * 100)}
	/>
{:else}
	<div>
		<Stepper
			label={t('{label}, pieds', { label })}
			value={feet}
			min={0}
			max={Math.floor(inchesOf(max) / FOOT)}
			step={1}
			jump={1}
			digits={0}
			unit="foot"
			onchange={(next) => change(fromInches(inches + (next - feet) * FOOT))}
		/>
		<!-- Au-delà de onze pouces, ou en deçà de zéro, les pieds changent. -->
		<Stepper
			label={t('{label}, pouces', { label })}
			value={inches % FOOT}
			min={0}
			max={inchesOf(max)}
			step={1}
			jump={1}
			digits={0}
			unit="inch"
			onchange={(next) => change(fromInches(feet * FOOT + next))}
		/>
	</div>
{/if}

<style>
	div {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: var(--space-2);
		/* Un nom sur deux lignes ne décale pas son champ. */
		align-items: end;
	}
</style>
