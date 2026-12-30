<script lang="ts">
	import { LOCALE, t } from '#lib/i18n/index.ts';
	import type { Names } from '#lib/automation.ts';
	import type { Automation, Trace } from '#lib/model.ts';
	import { cause, stepLines, verdictLines } from '#lib/trace.ts';
	import Verdicts from './Verdicts.svelte';

	interface Props {
		automation: Automation;
		trace: Trace;
		names: Names;
	}

	let { automation, trace, names }: Props = $props();

	const steps = $derived(stepLines(automation, trace.steps, names));
	const until = $derived(trace.steps.at(-1)?.until_ms);
	const precise = new Intl.DateTimeFormat(LOCALE, { timeStyle: 'medium' });
</script>

<div class="story">
	<p>{cause(automation, trace, names)}.</p>
	{#if trace.conditions.length > 0}
		<Verdicts lines={verdictLines(automation.conditions, trace.conditions, names)} />
	{/if}
	{#if steps.length > 0}
		<ol class="steps">
			{#each steps as step, index (index)}
				<li>
					<time>{precise.format(step.at_ms)}</time>
					<div>
						{step.text}
						{#if step.lines.length > 0}<Verdicts lines={step.lines} />{/if}
						{#each step.problems as problem, index (index)}
							<strong class="problem">{problem}</strong>
						{/each}
					</div>
				</li>
			{/each}
		</ol>
	{/if}
	{#if trace.outcome === 'running' && until}
		<p>{t('La suite à {value}.', { value: precise.format(until) })}</p>
	{/if}
</div>

<style>
	.story {
		display: grid;
		gap: var(--space-4);
		padding-bottom: var(--space-5);
		font-size: var(--text-m);
	}

	.steps {
		display: grid;
		gap: var(--space-3);
	}

	.steps li {
		display: flex;
		gap: var(--space-4);
	}

	.steps time {
		flex: 0 0 4.75rem;
	}

	.steps li div {
		display: grid;
		gap: var(--space-1);
		min-width: 0;
	}

	.problem {
		padding: var(--space-1) var(--space-3);
		border-radius: var(--radius);
		background: var(--alarm);
		color: var(--on-alarm);
	}

	ol {
		margin: 0;
		padding: 0;
		list-style: none;
	}

	time {
		font-variant-numeric: tabular-nums;
	}

	strong {
		font-weight: var(--strong);
	}
</style>
