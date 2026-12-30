<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { Toggle } from '@ui-sdk/svelte/toggle';
	import { DAYS } from '#lib/automation.ts';
	import type { Day } from '#lib/model.ts';

	let { days, onchange }: { days?: Day[]; onchange: (days?: Day[]) => void } = $props();

	const every = $derived(!days?.length);

	function toggle(day: Day) {
		const known = every ? DAYS.map(([day]) => day) : (days ?? []);
		const next = known.includes(day) ? known.filter((other) => other !== day) : [...known, day];
		// Une liste vide veut dire tous les jours.
		onchange(next.length === 0 || next.length === DAYS.length ? undefined : next);
	}
</script>

<span role="group" aria-label={t('Jours concernés')}>
	{#each DAYS as [day, name] (day)}
		<Toggle
			class="day"
			aria-label={name}
			pressed={every || (days?.includes(day) ?? false)}
			title={name}
			onPressedChange={() => toggle(day)}
		>
			{name.charAt(0).toUpperCase()}
		</Toggle>
	{/each}
</span>

<style>
	span {
		display: inline-flex;
		gap: var(--space-1);
	}

	span :global(.day) {
		width: calc(var(--touch) - var(--space-2));
		height: var(--touch);
		padding: 0;
		border: var(--hairline) solid var(--edge);
		border-radius: var(--radius);
		background: var(--paper);
		color: var(--ink);
		font-size: var(--text-s);
		font-weight: var(--strong);
	}

	span :global(.day[data-pressed]) {
		border-color: transparent;
		background: var(--light);
		color: var(--on-light);
	}
</style>
