<script lang="ts">
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import Icon from '#lib/components/Icon.svelte';
	import TraceStory from '#lib/components/TraceStory.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { moment } from '#lib/format.ts';
	import type { Automation, Numbered, Scene, Trace } from '#lib/model.ts';
	import { outcomeText } from '#lib/trace.ts';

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
				<li>
					<details open={index === 0}>
						<summary>
							<strong>{outcomeText(trace)}</strong>
							<time datetime={new Date(trace.at_ms).toISOString()}>
								{moment(trace.at_ms, now())}
							</time>
						</summary>
						<TraceStory {automation} {trace} {names} />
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

	strong,
	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
