<script module lang="ts">
	export interface PickerOption {
		value: string;
		label: string;
		group?: string;
	}
</script>

<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import {
		Select,
		SelectContent,
		SelectGroup,
		SelectGroupLabel,
		SelectItem,
		SelectItemIndicator,
		SelectTrigger,
		type ListData
	} from '@ui-sdk/svelte/select';
	import Icon from './Icon.svelte';

	interface Props {
		/** Ce que la liste règle, lu à voix haute. */
		label: string;
		value: string;
		options: PickerOption[];
		/** Le texte affiché, s'il diffère du choix de la liste. */
		text?: string;
		disabled?: boolean;
		/** `word` s'écrit dans une phrase. */
		look?: 'word' | 'field';
		onchange: (value: string) => void;
	}

	let { label, value, options, text, disabled = false, look = 'field', onchange }: Props = $props();

	const chosen = $derived(options.find((option) => option.value === value));
	const shown = $derived(text ?? chosen?.label ?? t('à choisir'));
	const groups = $derived(
		[...new Set(options.map(({ group }) => group))].map((name) => ({
			name,
			options: options.filter(({ group }) => group === name)
		}))
	);
	const items = $derived<ListData>(
		groups.flatMap(({ name, options }): ListData[number][] => {
			const plain = options.map(({ value, label }) => ({ value, label }));
			return name ? [{ type: 'group' as const, label: name, items: plain }] : plain;
		})
	);
</script>

{#snippet list(options: PickerOption[])}
	{#each options as option (option.value)}
		<SelectItem class="popup-item" value={option.value}>
			{option.label}
			<SelectItemIndicator><Icon name="check" /></SelectItemIndicator>
		</SelectItem>
	{/each}
{/snippet}

<Select
	{items}
	{disabled}
	required
	value={chosen ? value : null}
	onValueChange={(next) => {
		if (typeof next === 'string') onchange(next);
	}}
>
	<SelectTrigger class={['picker', look, { empty: value === '' }]} aria-label={label}>
		<span>{shown}</span>
		{#if look === 'field'}<Icon name="down" />{/if}
	</SelectTrigger>
	<SelectContent class="popup">
		{#each groups as { name, options } (name)}
			{#if name}
				<SelectGroup>
					<SelectGroupLabel class="popup-label">{name}</SelectGroupLabel>
					{@render list(options)}
				</SelectGroup>
			{:else}
				{@render list(options)}
			{/if}
		{/each}
	</SelectContent>
</Select>

<style>
	:global(.picker) {
		display: inline-flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-2);
		max-width: 100%;
		min-height: var(--touch);
		padding: 0 var(--space-3);
		border: var(--hairline) solid var(--edge);
		border-radius: var(--radius);
		background: var(--paper);
		color: var(--ink);
		font-weight: var(--strong);
		line-height: 1.25;
		text-align: start;
	}

	:global(.picker.word) {
		font-size: inherit;
	}

	:global(.picker.empty) {
		border-style: dashed;
		border-color: currentColor;
	}

	:global(.picker:hover:not([data-disabled])),
	:global(.picker[data-popup-open]) {
		border-color: currentColor;
	}

	:global(.picker[data-disabled]) {
		cursor: default;
	}
</style>
