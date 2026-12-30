<script lang="ts">
	import { several, t } from '#lib/i18n/index.ts';
	import { UNITS, unitOf } from '#lib/automation.ts';
	import NumberWord from './NumberWord.svelte';
	import Word from './Word.svelte';

	/** Le modèle s'arrête à un jour. */
	const LONGEST = 24 * 60 * 60;

	let { seconds, onchange }: { seconds: number; onchange: (seconds: number) => void } = $props();

	const unit = $derived(unitOf(seconds));
	const count = $derived(seconds / unit.seconds);
</script>

<NumberWord
	label={t('Durée')}
	value={count}
	min={1}
	max={LONGEST / unit.seconds}
	onchange={(next) => onchange(Math.round(next) * unit.seconds)}
/>
<Word
	label={t('Unité de la durée')}
	value={String(unit.seconds)}
	options={UNITS.map(({ seconds, one, many }) => ({
		value: String(seconds),
		label: several(count) ? many : one
	}))}
	onchange={(next) => onchange(Math.min(LONGEST, count * Number(next)))}
/>
