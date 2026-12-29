<script lang="ts">
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import Icon from '#lib/components/Icon.svelte';
	import Verdicts from '#lib/components/Verdicts.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { moment } from '#lib/format.ts';
	import type { Automation, Numbered, Scene, Trace } from '#lib/model.ts';
	import { cause, outcomeText, stepLines, verdictLines } from '#lib/trace.ts';

	const REFRESH = 3000;

	const connection = getConnection();
	const id = $derived(browser ? Number(page.url.searchParams.get('id')) : 0);

	let automation = $state.raw<Automation>();
	let scenes = $state.raw<Numbered<Scene>[]>([]);
	let traces = $state.raw<Trace[]>([]);
	const names = $derived({ home: connection.live.home, scenes });
	let problem = $state('');

	$effect(() => {
		if (connection.status !== 'open') return;
		void load();
		const timer = setInterval(() => {
			if (!document.hidden) void load();
		}, REFRESH);
		return () => clearInterval(timer);
	});

	async function load() {
		try {
			// Relue à chaque fois : une phrase changée ailleurs efface ses traces.
			const [automations, known, latest] = await Promise.all([
				read<Numbered<Automation>[]>('automations'),
				read<Numbered<Scene>[]>('scenes'),
				read<Trace[]>(`automations/${id}/traces`)
			]);
			automation = automations.find((automation) => automation.id === id);
			scenes = known;
			traces = latest;
			problem = '';
		} catch {
			problem = 'Cette histoire n’a pas pu être lue.';
		}
	}

	const precise = new Intl.DateTimeFormat('fr', { timeStyle: 'medium' });
	const now = () => new Date();
</script>

<svelte:head><title>{automation?.name ?? 'Histoire'} · Rusty Home</title></svelte:head>

<main>
	<header>
		<a href="/automatisations/" aria-label="Retour aux automatisations"><Icon name="back" /></a>
		<h1>{automation?.name ?? 'Automatisation'}</h1>
	</header>

	{#if problem}<p role="alert">{problem}</p>{/if}

	{#if automation}
		{#if traces.length === 0}
			<p>
				{automation.enabled
					? 'Rien ne l’a lancée depuis le démarrage du serveur ou sa dernière modification.'
					: 'Elle est suspendue.'}
			</p>
		{/if}
		<ol>
			{#each traces as trace, index (trace.id)}
				{const steps = $derived(stepLines(automation, trace.steps, names))}
				{const until = $derived(trace.steps.at(-1)?.until_ms)}
				<li>
					<details open={index === 0}>
						<summary>
							<strong>{outcomeText(trace)}</strong>
							<time datetime={new Date(trace.at_ms).toISOString()}>
								{moment(trace.at_ms, now())}
							</time>
						</summary>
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
								<p>La suite à {precise.format(until)}.</p>
							{/if}
						</div>
					</details>
				</li>
			{/each}
		</ol>
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-5);
		max-width: 44rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	header {
		display: flex;
		align-items: center;
		gap: var(--space-3);
	}

	header a {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-3));
		place-items: center;
	}

	h1 {
		min-width: 0;
		overflow-wrap: anywhere;
	}

	ol {
		margin: 0;
		padding: 0;
		list-style: none;
	}

	main > ol:not(:empty) {
		border-top: var(--line) solid var(--wall);
	}

	main > ol > li {
		border-bottom: var(--line) solid var(--wall);
	}

	summary {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 0 var(--space-4);
		min-height: calc(var(--touch) + var(--space-3));
		cursor: pointer;
	}

	time {
		font-variant-numeric: tabular-nums;
	}

	.story {
		display: grid;
		gap: var(--space-4);
		padding-bottom: var(--space-5);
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

	strong,
	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
