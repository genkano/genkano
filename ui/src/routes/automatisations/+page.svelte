<script lang="ts">
	import { LOCALE, t } from '#lib/i18n/index.ts';
	import { read, request } from '#lib/api.ts';
	import { sentence, unlocking, usesSun } from '#lib/automation.ts';
	import Button from '#lib/components/Button.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Link from '#lib/components/Link.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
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
			problem = t('Les automatisations n’ont pas pu être lues.');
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

<svelte:head><title>{t('Automatisations')} · Rusty Home</title></svelte:head>

<main>
	<div>
		<PageHeader title={t('Automatisations')} />
		<Notices />
	</div>
	{#if problem}<p role="alert">{problem}</p>{/if}
	{#if !connection.live.automated}
		<p role="status">
			{t('Les automatisations sont arrêtées : rien ne se fait tout seul.')}
			{#if admin}<Link href="/extensions/">{t('Remettre leur extension en marche')}</Link>{/if}
		</p>
	{/if}

	{#if automations}
		<section>
			{#if automations.length > 0}
				<ul>
					{#each automations as automation (automation.id)}
						<li class={{ paused: !automation.enabled }}>
							<div>
								<h2>
									{#if admin}
										<Link href="/automatisation/?id={automation.id}">{automation.name}</Link>
									{:else}
										{automation.name}
									{/if}
								</h2>
								<p>{sentence(automation, { home: connection.live.home, scenes })}</p>
								<Link
									class="trace"
									href="/trace/?id={automation.id}"
									aria-label={t('Ce qu’elle a fait : {name}', { name: automation.name })}
								>
									{t('Ce qu’elle a fait')}
								</Link>
							</div>
							<Switch
								label={t('{name} active', { name: automation.name })}
								confirm={automation.enabled
									? undefined
									: t('Activer l’automatisation « {name} ».', { name: automation.name })}
								checked={automation.enabled}
								disabled={!admin || !open}
								onchange={(enabled) => enable(automation, enabled)}
							/>
						</li>
					{/each}
				</ul>
			{:else}
				<p>
					{t('Rien ne se fait tout seul pour l’instant. {value}', {
						value: admin
							? t('Écris une première phrase, par exemple pour éteindre le couloir.')
							: ''
					})}
				</p>
			{/if}
			{#if admin}
				<Link class="new" href="/automatisation/">
					<Icon name="plus" />{t('Nouvelle automatisation')}
				</Link>
			{/if}
		</section>

		{#if sunless}
			<p role="status">
				{t('Une automatisation suit le soleil, mais le lieu de la maison manque : elle attend.')}
			</p>
		{/if}

		<section>
			<h2>{t('Scènes')}</h2>
			{#if scenes.length > 0}
				<ul>
					{#each scenes as { id, name, commands } (id)}
						<li>
							<div>
								<h3>
									{#if admin}<Link href="/scene/?id={id}">{name}</Link>{:else}{name}{/if}
								</h3>
								<p>
									{commands.length > 1
										? t('{length} réglages', { length: commands.length })
										: t('1 réglage')}
								</p>
							</div>
							<Button
								variant="outlined"
								aria-label={t('Appliquer {name}', { name })}
								confirm={unlocking({ name, commands })}
								disabled={!ready}
								onclick={() => change('POST', `scenes/${id}/run`)}
							>
								{t('Appliquer')}
							</Button>
						</li>
					{/each}
				</ul>
			{:else}
				<p>{t('Une scène applique plusieurs réglages d’un seul geste.')}</p>
			{/if}
			{#if admin}
				<Link class="new" href="/scene/"><Icon name="plus" />{t('Nouvelle scène')}</Link>
			{/if}
		</section>

		{#if presence}
			<section>
				<h2>{t('Présence')}</h2>
				<div class="line">
					<p>
						{#if connection.account}
							{presence.home ? t('Tu es à la maison.') : t('Tu es ailleurs.')}
							{presence.occupied === false ? t('La maison est vide.') : ''}
						{:else}
							{presence.home ? t('Quelqu’un est à la maison.') : t('La maison est vide.')}
						{/if}
					</p>
					<Switch
						label={connection.account ? t('Je suis à la maison') : t('Quelqu’un est à la maison')}
						checked={presence.home}
						disabled={!open}
						onchange={(home) => change('PUT', 'presence', { home })}
					/>
				</div>
			</section>
		{/if}

		{#if admin}
			<section>
				<h2>{t('Lieu de la maison')}</h2>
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
								? t('Latitude {value}, longitude {value2}, fuseau {time_zone}.', {
										value: place.latitude.toLocaleString(LOCALE),
										value2: place.longitude.toLocaleString(LOCALE),
										time_zone: place.time_zone
									})
								: t('Il sert à connaître l’heure du lever et du coucher du soleil.')}
						</p>
						<Button variant="outlined" onclick={() => (placing = true)}>
							{place ? t('Modifier le lieu') : t('Indiquer le lieu')}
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
		gap: var(--space-6);
		max-width: 44rem;
		margin-inline: auto;
		padding: var(--space-5);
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
		display: grid;
		gap: var(--space-2);
		width: 100%;
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li,
	.line {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-4);
		width: 100%;
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	li > div {
		min-width: 0;
		overflow-wrap: anywhere;
	}

	li :global(:is(h2, h3) a) {
		text-decoration: none;
	}

	.paused > div {
		opacity: 0.6;
	}

	li :global(.trace),
	section :global(.new) {
		display: inline-flex;
		align-items: center;
		gap: var(--space-2);
		min-height: var(--touch);
	}

	section :global(.new) {
		padding: 0 var(--space-4) 0 var(--space-3);
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
		font-weight: var(--strong);
		text-decoration: none;
	}

	li :global(.trace) {
		margin-bottom: calc(-1 * var(--space-2));
		font-size: var(--text-s);
	}

	[role='alert'],
	[role='status'] {
		font-weight: var(--strong);
	}
</style>
