<script lang="ts">
	import type { HTMLButtonAttributes } from 'svelte/elements';

	interface Props extends HTMLButtonAttributes {
		variant?: 'filled' | 'outlined';
	}

	let { variant = 'filled', type = 'button', children, ...rest }: Props = $props();
</script>

<button class={variant} {type} {...rest}>{@render children?.()}</button>

<style>
	button {
		min-height: calc(var(--touch) + var(--space-2));
		padding: 0 var(--space-5);
		border: var(--line) solid var(--action);
		border-radius: var(--radius);
		font-weight: var(--strong);
		transition: scale var(--fast) var(--ease);
	}

	.filled {
		background: var(--action);
		color: var(--on-action);
	}

	.outlined {
		border-color: currentColor;
		background: transparent;
		color: inherit;
	}

	button:active {
		scale: 0.97;
	}

	button[aria-busy='true'] {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	button:disabled {
		opacity: 0.55;
		cursor: default;
	}
</style>
