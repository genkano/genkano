<script lang="ts" generics="T extends string">
	interface Props {
		label: string;
		options: { value: T; name: string }[];
		value: T | undefined;
		disabled?: boolean;
		onchange: (value: T) => void;
	}

	let { label, options, value, disabled = false, onchange }: Props = $props();

	const name = $props.id();
</script>

<fieldset {disabled}>
	<legend>{label}</legend>
	<div>
		{#each options as option (option.value)}
			<label>
				<input
					type="radio"
					{name}
					value={option.value}
					checked={option.value === value}
					onchange={() => onchange(option.value)}
				/>{option.name}
			</label>
		{/each}
	</div>
</fieldset>

<style>
	fieldset {
		min-width: 0;
		margin: 0;
		padding: 0;
		border: 0;
	}

	legend {
		margin-bottom: var(--space-2);
		padding: 0;
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	div {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	label {
		display: grid;
		min-height: var(--touch);
		padding: 0 var(--space-4);
		border: var(--line) solid currentColor;
		border-radius: var(--radius);
		align-items: center;
		cursor: pointer;
	}

	label:has(:checked) {
		border-color: var(--light);
		background: var(--light);
		color: var(--on-light);
		font-weight: var(--strong);
	}

	label:has(:focus-visible) {
		outline: var(--line) solid currentColor;
		outline-offset: 2px;
	}

	fieldset:disabled label {
		opacity: 0.55;
		cursor: default;
	}

	input {
		position: absolute;
		appearance: none;
	}
</style>
