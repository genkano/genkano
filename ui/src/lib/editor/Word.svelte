<script module lang="ts">
	export interface WordOption {
		value: string;
		label: string;
		group?: string;
	}
</script>

<script lang="ts">
	interface Props {
		/** Ce que le mot règle, lu à voix haute. */
		label: string;
		value: string;
		options: WordOption[];
		/** Le mot affiché, s'il diffère du choix de la liste. */
		text?: string;
		onchange: (value: string) => void;
	}

	let { label, value, options, text, onchange }: Props = $props();

	const chosen = $derived(options.find((option) => option.value === value));
	const shown = $derived(text ?? chosen?.label ?? 'à choisir');
	const groups = $derived([...new Set(options.map(({ group }) => group))]);
</script>

<!-- La vraie liste couvre le mot : le clavier, la voix et le téléphone la connaissent déjà. -->
<span class={['word', { empty: value === '' }]}>
	<span aria-hidden="true">{shown}</span>
	<select
		aria-label={label}
		required
		{value}
		onchange={(event) => onchange(event.currentTarget.value)}
	>
		{#if !chosen}<option {value} disabled>{shown}</option>{/if}
		{#each groups as group (group)}
			{#if group}
				<optgroup label={group}>
					{#each options.filter((option) => option.group === group) as option (option.value)}
						<option value={option.value}>{option.label}</option>
					{/each}
				</optgroup>
			{:else}
				{#each options.filter((option) => !option.group) as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			{/if}
		{/each}
	</select>
</span>

<style>
	.word {
		display: inline-grid;
		position: relative;
		align-items: center;
		max-width: 100%;
		min-height: var(--touch);
		padding: 0 var(--space-3);
		border-bottom: var(--line) solid var(--ink);
		border-radius: var(--radius) var(--radius) 0 0;
		background: var(--paper);
		font-weight: var(--strong);
		line-height: 1.25;
	}

	.empty {
		border-bottom-style: dashed;
	}

	.word:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	select {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		opacity: 0;
		font-size: var(--text-m);
		cursor: pointer;
	}

	option,
	optgroup {
		background: var(--paper);
		color: var(--ink);
	}
</style>
