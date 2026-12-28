<script lang="ts">
	import type { HTMLInputAttributes } from 'svelte/elements';

	interface Props extends HTMLInputAttributes {
		label: string;
		value: string;
		hint?: string;
	}

	let { label, value = $bindable(), hint, ...rest }: Props = $props();
	const id = $props.id();
</script>

<div>
	<label for={id}>{label}</label>
	<input {id} required bind:value aria-describedby={hint ? `${id}-hint` : undefined} {...rest} />
	{#if hint}<p id="{id}-hint">{hint}</p>{/if}
</div>

<style>
	div {
		display: grid;
		gap: var(--space-1);
	}

	label {
		font-weight: var(--strong);
	}

	input {
		width: 100%;
		min-height: calc(var(--touch) + var(--space-2));
		padding: 0 var(--space-4);
		border: var(--line) solid var(--ink);
		border-radius: var(--radius);
		background: var(--paper);
		color: inherit;
		font: inherit;
	}

	p {
		font-size: var(--text-s);
	}
</style>
