<script lang="ts">
	import { read, request } from '#lib/api.ts';
	import { sentence, usesSun } from '#lib/automation.ts';
	import Button from '#lib/components/Button.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PlaceForm from '#lib/components/PlaceForm.svelte';
	import Switch from '#lib/components/Switch.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Automation, Numbered, Place, Presence, Scene } from '#lib/model.ts';

	const connection = getConnection();
	const { admin, ready } = $derived(connection);
	const open = $derived(connection.status === 'open');

	let automations = $state.raw<Numbered<Automation>[]>();
	let scenes = $state.raw<Numbered<Scene>[]>([]);
	let place = $state.raw<Place | null>(null);
	let presence = $state.raw<Presence>();
	let placing = $state(false);
	let problem = $state<string | null>(null);

	const sunless = $derived(!place && automations?.some(usesSun));

	// Aussi après une coupure : une autre personne a pu changer la liste.
	$effect(() => {
		if (open) void load();
	});

	async function load() {
		try {
			[automations, scenes, place, presence] = await Promise.all([
				read<Numbered<Automation>[]>('automations'),
				read<Numbered<Scene>[]>('scenes'),
				read<Place | null>('place'),
				read<Presence>('presence')
			]);
			problem = null;
		} catch {
			problem = 'Les automatisations n’ont pas pu être lues.';
		}
	}

	async function change(method: 'POST' | 'PUT', path: string, body?: unknown) {
		const refused = await request(method, path, body);
		await load();
		problem ??= refused;
	}

	function enable({ id, ...automation }: Numbered<Automation>, enabled: boolean) {
		void change('PUT', `automations/${id}`, { ...automation, enabled });
	}
</script>

<svelte:head><title>Automatisations · Rusty Home</title></svelte:head>

<main>
	<div>
		<header>
			<a href="/" aria-label="Retour à la maison"><Icon name="back" /></a>
			<h1>Automatisations</h1>
		</header>
		<Notices />
	</div>
	{#if problem}<p role="alert">{problem}</p>{/if}

	{#if automations}
		<section>
			{#if automations.length > 0}
				<ul>
					{#each automations as automation (automation.id)}
						<li class={{ paused: !automation.enabled }}>
							<div>
								<h2>
									{#if admin}
										<a href="/automatisation/?id={automation.id}">{automation.name}</a>
									{:else}
										{automation.name}
									{/if}
								</h2>
								<p>{sentence(automation, { home: connection.live.home, scenes })}</p>
								<a
									class="trace"
									href="/trace/?id={automation.id}"
									aria-label="Ce que {automation.name} a fait"
								>
									Ce qu’elle a fait
								</a>
							</div>
							<Switch
								label="{automation.name} active"
								checked={automation.enabled}
								disabled={!admin || !open}
								onchange={(enabled) => enable(automation, enabled)}
							/>
						</li>
					{/each}
				</ul>
			{:else}
				<p>
					Rien ne se fait tout seul pour l’instant.
					{admin ? 'Écris une première phrase, par exemple pour éteindre le couloir.' : ''}
				</p>
			{/if}
			{#if admin}<a class="new" href="/automatisation/">+ Nouvelle automatisation</a>{/if}
		</section>

		{#if sunless}
			<p role="status">
				Une automatisation suit le soleil, mais le lieu de la maison manque : elle attend.
			</p>
		{/if}

		<section>
			<h2>Scènes</h2>
			{#if scenes.length > 0}
				<ul>
					{#each scenes as { id, name, commands } (id)}
						<li>
							<div>
								<h3>
									{#if admin}<a href="/scene/?id={id}">{name}</a>{:else}{name}{/if}
								</h3>
								<p>{commands.length > 1 ? `${commands.length} réglages` : '1 réglage'}</p>
							</div>
							<Button
								variant="outlined"
								aria-label="Appliquer {name}"
								disabled={!ready}
								onclick={() => change('POST', `scenes/${id}/run`)}
							>
								Appliquer
							</Button>
						</li>
					{/each}
				</ul>
			{:else}
				<p>Une scène applique plusieurs réglages d’un seul geste.</p>
			{/if}
			{#if admin}<a class="new" href="/scene/">+ Nouvelle scène</a>{/if}
		</section>

		{#if presence}
			<section>
				<h2>Présence</h2>
				<div class="line">
					<p>
						{#if connection.account}
							{presence.home ? 'Tu es à la maison.' : 'Tu es ailleurs.'}
							{presence.occupied === false ? 'La maison est vide.' : ''}
						{:else}
							{presence.home ? 'Quelqu’un est à la maison.' : 'La maison est vide.'}
						{/if}
					</p>
					<Switch
						label={connection.account ? 'Je suis à la maison' : 'Quelqu’un est à la maison'}
						checked={presence.home}
						disabled={!open}
						onchange={(home) => change('PUT', 'presence', { home })}
					/>
				</div>
			</section>
		{/if}

		{#if admin}
			<section>
				<h2>Lieu de la maison</h2>
				{#if placing}
					<PlaceForm
						{place}
						onsaved={async () => {
							placing = false;
							await load();
						}}
					/>
				{:else}
					<div class="line">
						<p>
							{place
								? `Latitude ${place.latitude.toLocaleString('fr')}, longitude ${place.longitude.toLocaleString('fr')}, fuseau ${place.time_zone}.`
								: 'Il sert à connaître l’heure du lever et du coucher du soleil.'}
						</p>
						<Button variant="outlined" onclick={() => (placing = true)}>
							{place ? 'Modifier le lieu' : 'Indiquer le lieu'}
						</Button>
					</div>
				{/if}
			</section>
		{/if}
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
		margin-bottom: var(--space-4);
	}

	header a {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-3));
		place-items: center;
	}

	section {
		display: grid;
		gap: var(--space-3);
		justify-items: start;
	}

	h2,
	h3 {
		margin: 0;
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	h3 {
		font-size: var(--text-m);
	}

	ul {
		width: 100%;
		margin: 0;
		padding: 0;
		border-top: var(--line) solid var(--wall);
		list-style: none;
	}

	li,
	.line {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-4);
		width: 100%;
	}

	li {
		padding-block: var(--space-4);
		border-bottom: var(--line) solid var(--wall);
	}

	li > div {
		min-width: 0;
		overflow-wrap: anywhere;
	}

	.paused > div {
		opacity: 0.6;
	}

	.trace,
	.new {
		display: inline-grid;
		min-height: var(--touch);
		align-items: center;
		font-weight: var(--strong);
	}

	.trace {
		font-size: var(--text-s);
		font-weight: var(--regular);
	}

	[role='alert'],
	[role='status'] {
		font-weight: var(--strong);
	}
</style>
