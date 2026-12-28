<script lang="ts">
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

<span role="group" aria-label="Jours concernés">
	{#each DAYS as [day, name] (day)}
		<button
			type="button"
			aria-label={name}
			aria-pressed={every || days?.includes(day)}
			title={name}
			onclick={() => toggle(day)}
		>
			{name.charAt(0).toUpperCase()}
		</button>
	{/each}
</span>

<style>
	span {
		display: inline-flex;
		gap: var(--space-1);
	}

	button {
		width: calc(var(--touch) - var(--space-2));
		height: var(--touch);
		padding: 0;
		border: var(--line) solid var(--ink);
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		font-size: var(--text-s);
		font-weight: var(--strong);
	}

	button[aria-pressed='true'] {
		background: var(--ink);
		color: var(--ground);
	}
</style>
