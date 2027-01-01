<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { Button } from '@ui-sdk/svelte/button';
	import type { ComponentProps, Snippet } from 'svelte';

	interface Props extends Omit<ComponentProps<typeof Button>, 'class' | 'children'> {
		/** `light` sert aux panneaux sombres, `plain` aux gestes secondaires. */
		variant?: 'filled' | 'outlined' | 'light' | 'plain';
		/** Ce que fait le bouton, si un agent IA doit d'abord demander l'accord de la personne. */
		confirm?: string;
		/** Remplace le dessin habituel. */
		class?: string;
		children?: Snippet;
	}

	let { variant = 'filled', confirm, class: extra, children, ...rest }: Props = $props();
</script>

<Button
	class={extra ?? ['button', variant]}
	pendingAnnouncement={t('En cours')}
	data-agent-confirm={confirm}
	{...rest}
	{children}
/>

<style>
	:global(.button) {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		gap: var(--space-2);
		min-height: var(--touch);
		padding: var(--space-1) var(--space-4);
		border: var(--hairline) solid transparent;
		border-radius: var(--radius);
		font-weight: var(--strong);
		line-height: 1.2;
		text-decoration: none;
		transition:
			scale var(--fast) var(--ease),
			background var(--fast) var(--ease);
	}

	:global(.button.filled) {
		background: var(--action);
		color: var(--on-action);
	}

	:global(.button.outlined) {
		border-color: color-mix(in srgb, currentColor 32%, transparent);
		background: transparent;
		color: inherit;
	}

	:global(.button.outlined:hover),
	:global(.button.plain:hover) {
		background: color-mix(in srgb, currentColor 9%, transparent);
	}

	:global(.button.light) {
		background: var(--light);
		color: var(--on-light);
	}

	:global(.button.plain) {
		background: transparent;
		color: inherit;
	}

	:global(.button:active) {
		scale: 0.97;
	}

	:global(.button[aria-busy='true']),
	:global(.button[data-pending]) {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	/* Le rond qui tourne suffit à montrer l'attente. */
	:global(.button:has(.spinner)) {
		animation: none;
	}

	:global(.button[data-disabled]:not(:has(.spinner))) {
		opacity: 0.5;
		cursor: default;
	}
</style>
