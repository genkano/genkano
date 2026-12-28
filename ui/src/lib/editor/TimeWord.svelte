<script lang="ts">
	let { label, value = $bindable() }: { label: string; value: string } = $props();
</script>

<input type="time" required aria-label={label} bind:value />

<style>
	input {
		min-height: var(--touch);
		padding: 0 var(--space-3);
		border: 0;
		border-bottom: var(--line) solid var(--ink);
		border-radius: var(--radius) var(--radius) 0 0;
		background: var(--paper);
		color: inherit;
		font: inherit;
		font-weight: var(--strong);
	}
</style>
