<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import type { NumberCapability, Thermostat } from '#lib/model.ts';
	import { QUANTITIES } from '#lib/quantity.ts';
	import NumberWord from './NumberWord.svelte';

	interface Props {
		capability: NumberCapability;
		/** La valeur du modèle. */
		value: number;
		/** Les limites de l'appareil, plus étroites que celles du modèle. */
		thermostat?: Thermostat;
		onchange: (value: number) => void;
	}

	let { capability, value, thermostat, onchange }: Props = $props();

	const quantity = $derived(QUANTITIES[capability]);
	const limits = $derived(
		thermostat && capability === 'target_temperature'
			? { min: quantity.show(thermostat.min), max: quantity.show(thermostat.max) }
			: { min: quantity.min, max: quantity.max }
	);
</script>

<NumberWord
	label={t('Valeur')}
	value={quantity.show(value)}
	{...limits}
	step={quantity.step}
	unit={quantity.unit}
	onchange={(shown) => onchange(quantity.read(shown))}
/>
