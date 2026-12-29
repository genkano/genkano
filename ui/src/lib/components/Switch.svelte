<script lang="ts">
	import { Switch, SwitchThumb } from '@ui-sdk/svelte/switch';

	interface Props {
		label: string;
		checked: boolean;
		disabled?: boolean;
		/** Ce que fait l'interrupteur, si un agent IA doit d'abord demander l'accord de la personne. */
		confirm?: string;
		/** L'état montré ne change qu'avec `checked`, donc avec la réponse du serveur. */
		onchange: (checked: boolean) => void;
	}

	let { label, checked, disabled = false, confirm, onchange }: Props = $props();
</script>

<Switch
	class="switch"
	aria-label={label}
	data-agent-confirm={confirm}
	{checked}
	{disabled}
	onCheckedChange={(next) => onchange(next)}
>
	<SwitchThumb class="knob" />
</Switch>

<style>
	:global(.switch) {
		--knob: 1.375rem;
		position: relative;
		display: inline-flex;
		flex: none;
		align-items: center;
		width: 3.25rem;
		height: 1.875rem;
		padding: 0.25rem;
		border: 0;
		border-radius: 1rem;
		background: var(--lamp-off);
		cursor: pointer;
		transition: background var(--fast) var(--ease);
	}

	/* La zone à toucher dépasse le dessin. */
	:global(.switch::before) {
		position: absolute;
		inset: calc((var(--touch) - 1.875rem) / -2) 0;
		content: '';
	}

	:global(.switch[data-checked]) {
		background: var(--light);
	}

	:global(.knob) {
		display: block;
		width: var(--knob);
		height: var(--knob);
		border-radius: var(--round);
		background: var(--lamp-on);
		box-shadow: 0 1px 3px color-mix(in srgb, var(--on-light) 40%, transparent);
		transition: translate var(--fast) var(--ease);
	}

	:global(.knob[data-checked]) {
		background: var(--on-light);
		translate: var(--knob);
	}

	:global(.switch[data-disabled]) {
		opacity: 0.5;
		cursor: default;
	}
</style>
