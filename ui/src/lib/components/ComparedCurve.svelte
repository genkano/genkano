<script lang="ts">
	import type { Measure } from '#lib/history.ts';
	import type { Curve, Period } from '#lib/model.ts';
	import { CurveReader } from '#lib/reader.svelte.ts';
	import Button from './Button.svelte';
	import CurveView from './CurveView.svelte';
	import Icon from './Icon.svelte';

	interface Props {
		measure: Measure;
		title: string;
		period: Period;
		/** L'échelle commune à toutes les courbes. */
		ticks: number[];
		/** Le moment montré sur toutes les courbes. */
		at?: number;
		onload: (key: string, curve: Curve | undefined) => void;
		onremove?: () => void;
	}

	let { measure, title, period, ticks, at = $bindable(), onload, onremove }: Props = $props();

	const reader = new CurveReader(() => ({ measure: { ...measure, label: title }, period }));

	$effect(() => {
		const key = measure.key;
		onload(key, reader.loaded?.answer);
		return () => onload(key, undefined);
	});
</script>

<li>
	<div class="head">
		<h2>{title}</h2>
		{#if onremove}
			<Button variant="plain" aria-label="Retirer {title}" onclick={onremove}>
				<Icon name="close" />
			</Button>
		{/if}
	</div>
	<CurveView {reader} {ticks} bind:at small />
</li>

<style>
	li {
		min-width: 0;
		padding: var(--space-3) var(--space-5) var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	.head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		min-height: var(--touch);
	}

	h2 {
		font-size: var(--text-m);
		font-weight: var(--strong);
	}
</style>
