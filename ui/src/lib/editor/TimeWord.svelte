<script lang="ts">
	import { TimeInput } from '@ui-sdk/svelte/time-input';

	let { label, value = $bindable() }: { label: string; value: string } = $props();
</script>

<TimeInput
	class="time"
	required
	hourCycle={24}
	aria-label={label}
	value={value || null}
	onValueChange={(next) => (value = next ?? '')}
/>

<style>
	:global(.time) {
		display: inline-flex;
		align-items: center;
		min-height: var(--touch);
		padding: 0 var(--space-3);
		border: var(--hairline) solid var(--edge);
		border-radius: var(--radius);
		background: var(--paper);
		color: var(--ink);
		font-variant-numeric: tabular-nums;
		font-weight: var(--strong);
	}

	:global(.time [data-type]:focus) {
		border-radius: 0.25rem;
		outline: none;
		background: var(--light);
		color: var(--on-light);
	}
</style>
