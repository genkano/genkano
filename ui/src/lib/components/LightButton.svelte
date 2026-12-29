<script lang="ts">
	import { Toggle } from '@ui-sdk/svelte/toggle';
	import Icon, { type IconName } from './Icon.svelte';

	interface Props {
		label: string;
		icon?: IconName;
		on: boolean;
		busy?: boolean;
		disabled?: boolean;
		/** L'état montré ne change qu'avec `on`, donc avec la réponse de l'appareil. */
		onchange: (on: boolean) => void;
	}

	let { label, icon = 'lamp', on, busy = false, disabled = false, onchange }: Props = $props();
</script>

<Toggle
	class="round"
	aria-label={label}
	aria-busy={busy}
	pressed={on}
	{disabled}
	onPressedChange={(next) => onchange(next)}
>
	<Icon name={icon} />
</Toggle>

<style>
	:global(.round) {
		z-index: 1;
		display: grid;
		flex: none;
		width: var(--touch);
		height: var(--touch);
		padding: 0;
		border: 0;
		border-radius: var(--round);
		background: color-mix(in srgb, var(--lamp-off) 80%, transparent);
		color: var(--on-floor);
		place-items: center;
		transition:
			background var(--fast) var(--ease),
			box-shadow var(--fast) var(--ease),
			scale var(--fast) var(--ease);
	}

	:global(.round[data-pressed]) {
		background: var(--lamp-on);
		color: var(--on-light);
		box-shadow: 0 2px 10px color-mix(in srgb, var(--on-light) 22%, transparent);
	}

	:global(.round[aria-busy='true']) {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	:global(.round[data-disabled]) {
		opacity: 0.5;
		cursor: default;
	}

	:global(.round:active:not([data-disabled])) {
		scale: 0.92;
	}

	:global(.round:focus-visible) {
		outline-color: currentColor;
	}
</style>
