<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import Button from './Button.svelte';
	import Icon, { type IconName } from './Icon.svelte';
	import LightButton from './LightButton.svelte';
	import Link from './Link.svelte';

	interface Props {
		title: string;
		text: string;
		/** La mesure principale, en grand. */
		value?: string;
		/** La page qui en dit plus. */
		href?: string;
		/** Part de lumière dans le fond, de 0 à 100. */
		share?: number;
		/** Le bouton de la carte. Sans lui, elle ne fait que montrer. */
		action?: {
			label: string;
			icon: IconName;
			pressed?: boolean;
			/** Voir `Button`. */
			confirm?: string;
			run: () => void;
		};
		busy?: boolean;
		disabled?: boolean;
	}

	let {
		title,
		text,
		value,
		href,
		share = 0,
		action,
		busy = false,
		disabled = false
	}: Props = $props();
</script>

<article class={{ lit: share > 0 }} style:--share="{share}%">
	{#if action}
		<div>
			{#if action.pressed === undefined}
				<Button
					class="round"
					aria-label={action.label}
					confirm={action.confirm}
					aria-busy={busy}
					{disabled}
					onclick={action.run}
				>
					<Icon name={action.icon} />
				</Button>
			{:else}
				<LightButton
					label={action.label}
					icon={action.icon}
					on={action.pressed}
					{busy}
					{disabled}
					onchange={action.run}
				/>
			{/if}
		</div>
	{/if}
	{#if value}<strong>{value}</strong>{/if}
	<h2>
		{#if href}<Link {href} aria-label={t('Ouvrir {title}', { title })}>
				{title}
			</Link>{:else}{title}{/if}
	</h2>
	<p>{text}</p>
</article>

<style>
	article {
		position: relative;
		display: flex;
		flex-direction: column;
		justify-content: flex-end;
		height: 100%;
		min-height: var(--tile);
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: color-mix(in srgb, var(--light) var(--share), var(--paper));
		color: var(--ink);
		box-shadow: var(--raised);
		overflow-wrap: anywhere;
		transition: background var(--lighting) var(--ease);
	}

	.lit {
		color: var(--on-light);
	}

	div {
		z-index: 1;
		margin: 0 auto auto 0;
		padding-bottom: var(--space-3);
	}

	.lit :global(.round:not([data-pressed])) {
		background: var(--lamp-on);
		color: var(--on-light);
	}

	strong {
		margin-block: auto var(--space-2);
		font-size: var(--text-xl);
		font-weight: var(--strong);
		font-variant-numeric: tabular-nums;
		line-height: 1.1;
	}

	h2 {
		font-size: var(--text-m);
		font-weight: var(--strong);
		line-height: 1.2;
	}

	p {
		margin-top: var(--space-1);
		font-size: var(--text-s);
		line-height: 1.35;
	}

	h2 :global(a) {
		text-decoration: none;
	}

	h2 :global(a::after) {
		position: absolute;
		inset: 0;
		border-radius: var(--radius-large);
		content: '';
	}

	h2 :global(a:focus-visible) {
		outline: none;
	}

	h2 :global(a:focus-visible::after) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}
</style>
