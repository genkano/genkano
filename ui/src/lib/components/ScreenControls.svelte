<script lang="ts">
	import type { ScreenControl, Settings } from '#lib/model.ts';
	import Button from './Button.svelte';
	import Choice from './Choice.svelte';
	import Icon from './Icon.svelte';
	import Picker from './Picker.svelte';

	interface Props {
		controls: ScreenControl[];
		/** Les réglages demandés, montrés sans attendre la réponse. */
		settings: Settings;
		onchange: (change: Settings) => void;
	}

	let { controls, settings, onchange }: Props = $props();
</script>

{#each controls as control, index (index)}
	{#if control.control === 'segments'}
		{const asked = $derived(settings[control.setting])}
		<Choice
			label={control.label}
			quiet
			options={control.options.map(({ value, label }) => ({ value, name: label }))}
			value={control.options.some(({ value }) => value === asked)
				? asked
				: (control.value ?? undefined)}
			onchange={(value) => onchange({ ...control.also, [control.setting]: value })}
		/>
	{:else if control.control === 'menu'}
		<Picker
			label={control.label}
			text={control.value === null ? control.label : undefined}
			value={control.value ?? ''}
			options={control.options.map(({ group, ...option }) => ({
				...option,
				group: group ?? undefined
			}))}
			onchange={(value) => onchange({ ...control.also, [control.setting]: value })}
		/>
	{:else if control.control === 'steps'}
		{const { previous, next } = $derived(control)}
		<div class="steps">
			<Button
				variant="plain"
				aria-label={control.previous_label}
				disabled={!previous}
				onclick={() => previous && onchange(previous)}
			>
				<Icon name="back" />
			</Button>
			<h2 aria-live="polite">{control.title}</h2>
			<Button
				variant="plain"
				aria-label={control.next_label}
				disabled={!next}
				onclick={() => next && onchange(next)}
			>
				<span class="forward"><Icon name="back" /></span>
			</Button>
		</div>
	{:else if control.control === 'remove'}
		{const { label, settings } = $derived(control)}
		<Button variant="plain" aria-label={label} onclick={() => onchange(settings)}>
			<Icon name="close" />
		</Button>
	{/if}
{/each}

<style>
	.steps {
		display: flex;
		align-items: center;
	}

	@media (max-width: 47.99rem) {
		.steps {
			flex: 1 1 100%;
			justify-content: space-between;
		}
	}

	h2 {
		min-width: 11rem;
		font-size: var(--text-m);
		font-weight: var(--strong);
		text-align: center;
	}

	.forward {
		display: grid;
		transform: scaleX(-1);
	}
</style>
