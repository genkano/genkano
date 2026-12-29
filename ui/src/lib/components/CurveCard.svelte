<script lang="ts">
	import { CurveReader } from '#lib/reader.svelte.ts';
	import type { Card } from '#lib/model.ts';
	import CurveView from './CurveView.svelte';

	let { card, label }: { card: Extract<Card, { card: 'curve' }>; label: string } = $props();

	const reader = new CurveReader(() => ({
		measure: { device: card.device, capability: card.capability, label },
		period: card.period
	}));
</script>

<section aria-label={label}>
	<h2>{label}</h2>
	<CurveView {reader} />
</section>

<style>
	section {
		height: 100%;
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	h2 {
		margin-bottom: var(--space-2);
		font-size: var(--text-m);
		font-weight: var(--strong);
	}
</style>
