<script lang="ts">
	import DurationWord from './DurationWord.svelte';
	import Word from './Word.svelte';

	let { seconds, onchange }: { seconds?: number; onchange: (seconds?: number) => void } = $props();
</script>

<Word
	label="Délai"
	value={seconds ? 'held' : 'now'}
	options={[
		{ value: 'now', label: 'aussitôt' },
		{ value: 'held', label: 'pendant' }
	]}
	onchange={(value) => onchange(value === 'held' ? 60 : undefined)}
/>
{#if seconds}<DurationWord {seconds} {onchange} />{/if}
