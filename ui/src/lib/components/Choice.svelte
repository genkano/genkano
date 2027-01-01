<script lang="ts" generics="T extends string">
	import {
		SegmentedControl,
		SegmentedControlIndicator,
		SegmentedControlItem
	} from '@ui-sdk/svelte/segmented-control';

	interface Props {
		label: string;
		/** L'appareil réglé, lu à voix haute quand la page en montre plusieurs. */
		owner?: string;
		/** Le nom du choix est lu à voix haute, sans être montré. */
		quiet?: boolean;
		options: { value: T; name: string }[];
		value: T | undefined;
		disabled?: boolean;
		onchange: (value: T) => void;
	}

	let { label, owner, quiet = false, options, value, disabled = false, onchange }: Props = $props();
</script>

<div class="choice">
	{#if !quiet}<span aria-hidden="true">{label}</span>{/if}
	<SegmentedControl
		class="segments"
		aria-label={owner ? `${label}, ${owner}` : label}
		value={value ?? null}
		{disabled}
		onValueChange={(next) => {
			if (next !== null) onchange(next as T);
		}}
	>
		<SegmentedControlIndicator class="indicator" />
		{#each options as option (option.value)}
			<SegmentedControlItem class="segment" value={option.value}>
				{option.name}
			</SegmentedControlItem>
		{/each}
	</SegmentedControl>
</div>

<style>
	.choice {
		display: grid;
		gap: var(--space-2);
		justify-items: start;
		min-width: 0;
	}

	span {
		font-weight: var(--strong);
	}

	.choice :global(.segments) {
		position: relative;
		display: flex;
		flex-wrap: wrap;
		max-width: 100%;
		padding: var(--space-1);
		border-radius: var(--radius);
		background: color-mix(in srgb, currentColor 10%, transparent);
	}

	.choice :global(.segments[data-disabled]) {
		opacity: 0.5;
	}

	.choice :global(.indicator) {
		position: absolute;
		top: var(--segmented-control-indicator-top);
		left: var(--segmented-control-indicator-left);
		width: var(--segmented-control-indicator-width);
		height: var(--segmented-control-indicator-height);
		border-radius: calc(var(--radius) - var(--space-1));
		background: var(--light);
		transition:
			top var(--fast) var(--ease),
			left var(--fast) var(--ease),
			width var(--fast) var(--ease);
	}

	.choice :global(.indicator:not([data-visible])) {
		display: none;
	}

	.choice :global(.segment) {
		z-index: 1;
		position: relative;
		flex: 1 0 auto;
		min-height: calc(var(--touch) - var(--space-1));
		padding: 0 var(--space-4);
		border: 0;
		border-radius: calc(var(--radius) - var(--space-1));
		background: transparent;
		color: inherit;
		font-weight: var(--strong);
	}

	.choice :global(.segment[data-checked]) {
		color: var(--on-light);
	}
</style>
