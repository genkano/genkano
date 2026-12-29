<script lang="ts">
	import Icon, { type IconName } from './Icon.svelte';

	interface Props {
		title: string;
		text: string;
		/** La page qui en dit plus. */
		href?: string;
		/** Part de lumière dans le fond, de 0 à 100. */
		share?: number;
		/** Le bouton de la carte. Sans lui, elle ne fait que montrer. */
		action?: { label: string; icon: IconName; pressed?: boolean; run: () => void };
		busy?: boolean;
		disabled?: boolean;
	}

	let { title, text, href, share = 0, action, busy = false, disabled = false }: Props = $props();
</script>

<article class={{ lit: share > 0 }} style:--share="{share}%">
	{#if action}
		<button
			type="button"
			aria-label={action.label}
			aria-pressed={action.pressed}
			aria-busy={busy}
			{disabled}
			onclick={action.run}
		>
			<Icon name={action.icon} />
		</button>
	{/if}
	<h2>
		{#if href}<a {href}>{title}</a>{:else}{title}{/if}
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
		padding: var(--space-3);
		border-radius: var(--radius);
		background: color-mix(in srgb, var(--light) var(--share), var(--floor));
		color: var(--on-floor);
		overflow-wrap: anywhere;
		transition: background var(--lighting) var(--ease);
	}

	.lit {
		color: var(--on-light);
	}

	h2 {
		font-size: var(--text-m);
		font-weight: var(--bold);
		line-height: 1.2;
	}

	/* Le titre ne passe pas sous le bouton. */
	button + h2 {
		margin-top: calc(var(--touch) + var(--space-2));
	}

	p {
		font-size: var(--text-s);
		line-height: 1.3;
	}

	a {
		text-decoration: none;
	}

	a::after {
		position: absolute;
		inset: 0;
		border-radius: var(--radius);
		content: '';
	}

	a:focus-visible {
		outline: none;
	}

	a:focus-visible::after {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	button {
		z-index: 1;
		position: absolute;
		top: var(--space-3);
		left: var(--space-3);
		display: grid;
		width: var(--touch);
		height: var(--touch);
		padding: 0;
		border: var(--line) solid var(--wall);
		border-radius: var(--round);
		place-items: center;
		background: var(--lamp-off);
		color: inherit;
		transition: scale var(--fast) var(--ease);
	}

	.lit button {
		background: var(--lamp-on);
	}

	button:active {
		scale: 0.92;
	}

	button[aria-busy='true'] {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	button:disabled {
		opacity: 0.55;
		cursor: default;
	}
</style>
