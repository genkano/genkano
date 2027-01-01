<script lang="ts">
	import { Field, FieldDescription, FieldLabel } from '@ui-sdk/svelte/field';
	import { Input } from '@ui-sdk/svelte/input';
	import type { ComponentProps } from 'svelte';

	interface Props extends Omit<ComponentProps<typeof Input>, 'value'> {
		label: string;
		value: string;
		hint?: string;
	}

	let { label, value = $bindable(), hint, ...rest }: Props = $props();
</script>

<Field class="field">
	<FieldLabel class="name">{label}</FieldLabel>
	<Input class="input" required bind:value {...rest} />
	{#if hint}<FieldDescription class="hint">{hint}</FieldDescription>{/if}
</Field>

<style>
	:global(.field) {
		display: grid;
		gap: var(--space-1);
		min-width: 0;
	}

	:global(.field .name) {
		font-weight: var(--strong);
	}

	:global(.field .input) {
		width: 100%;
		min-height: calc(var(--touch) + var(--space-1));
		padding: 0 var(--space-4);
		border: var(--hairline) solid var(--edge);
		border-radius: var(--radius);
		background: var(--paper);
		color: var(--ink);
		font: inherit;
	}

	:global(.field .input::placeholder) {
		color: color-mix(in srgb, currentColor 75%, transparent);
		opacity: 1;
	}

	:global(.field .hint) {
		font-size: var(--text-s);
	}
</style>
