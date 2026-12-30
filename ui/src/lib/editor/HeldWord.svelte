<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import DurationWord from './DurationWord.svelte';
	import Word from './Word.svelte';

	let { seconds, onchange }: { seconds?: number; onchange: (seconds?: number) => void } = $props();
</script>

<Word
	label={t('Délai')}
	value={seconds ? 'held' : 'now'}
	options={[
		{ value: 'now', label: t('aussitôt') },
		{ value: 'held', label: t('pendant') }
	]}
	onchange={(value) => onchange(value === 'held' ? 60 : undefined)}
/>
{#if seconds}<DurationWord {seconds} {onchange} />{/if}
