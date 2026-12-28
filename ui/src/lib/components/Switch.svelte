<script lang="ts">
	interface Props {
		label: string;
		checked: boolean;
		disabled?: boolean;
		onchange: (checked: boolean) => void;
	}

	let { label, checked, disabled = false, onchange }: Props = $props();
</script>

<input
	type="checkbox"
	role="switch"
	aria-label={label}
	{checked}
	{disabled}
	onchange={(event) => {
		onchange(event.currentTarget.checked);
		// Seule la réponse du serveur change l'état montré.
		event.currentTarget.checked = checked;
	}}
/>

<style>
	input {
		--knob: 1.25rem;
		flex: none;
		width: 3.25rem;
		height: 2rem;
		margin: 0;
		border: var(--line) solid var(--ink);
		border-radius: 1rem;
		appearance: none;
		background: transparent;
		cursor: pointer;
	}

	input::before {
		display: block;
		width: var(--knob);
		height: var(--knob);
		margin: 0.1875rem;
		border-radius: var(--round);
		background: var(--ink);
		content: '';
		transition: translate var(--fast) var(--ease);
	}

	input:checked {
		background: var(--light);
	}

	input:checked::before {
		background: var(--on-light);
		translate: var(--knob);
	}

	input:disabled {
		opacity: 0.55;
		cursor: default;
	}
</style>
