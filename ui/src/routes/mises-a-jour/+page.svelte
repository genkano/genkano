<script lang="ts">
	import { read, request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import LogList from '#lib/components/LogList.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Spinner from '#lib/components/Spinner.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { t } from '#lib/i18n/index.ts';
	import type { Installed, LogLine, Published, UpdateStep } from '#lib/model.ts';
	import { getVersions } from '#lib/versions.svelte.ts';

	/** Entre deux questions pendant une mise à jour. */
	const PACE = 1500;

	const STEPS: [UpdateStep, string][] = [
		['download', t('Télécharger la nouvelle version')],
		['prepare', t('Préparer la nouvelle version')],
		['backup', t('Copier la maison')],
		['restart', t('Redémarrer Genkano')]
	];

	const connection = getConnection();
	const versions = getVersions();
	const { admin, session } = $derived(connection);
	const simulated = $derived(session?.status === 'open');

	const known = $derived(versions.known);
	const last = $derived(known?.last);
	const running = $derived(last?.state === 'running');
	/** Revenir en arrière ne télécharge rien. */
	const steps = $derived(last?.wanted === 'rollback' ? STEPS.slice(1) : STEPS);

	/** Ce que raconte l'installateur, du début à la fin du dernier travail. */
	let story = $state.raw<LogLine[]>([]);
	let unread = $state(false);
	let problem = $state<string | null>(null);
	let searching = $state(false);
	/** Cette page a vu le travail commencer : elle en montre la fin. */
	let watched = $state(false);
	/** Le serveur s'est arrêté pour changer de version. */
	let away = $state(false);
	let asked = $state<'update' | 'rollback'>();
	let sending = $state(false);

	const reached = $derived(
		away ? steps.length - 1 : steps.findIndex(([step]) => step === last?.step)
	);

	$effect(() => {
		if (admin && !simulated) void load();
	});

	async function load() {
		try {
			await versions.load();
			unread = false;
		} catch {
			unread = true;
		}
		await listen();
	}

	async function listen() {
		try {
			const next = await read<LogLine[]>('updates/log');
			// Le même journal ne fait pas bouger la liste.
			if (next.length !== story.length || next.at(-1)?.at_ms !== story.at(-1)?.at_ms) story = next;
		} catch {
			// Le serveur redémarre : ce qui est déjà lu reste affiché.
		}
	}

	$effect(() => {
		if (!running) return;
		watched = true;
		const timer = setInterval(follow, PACE);
		return () => clearInterval(timer);
	});

	async function follow() {
		const response = await fetch('/api/v1/updates', {
			signal: AbortSignal.timeout(PACE * 2)
		}).catch(() => null);
		// Une maison revenue en arrière a oublié la session : il faut se reconnecter.
		if (response?.status === 401 || response?.status === 404) return location.reload();
		away = !response?.ok;
		if (!response?.ok) return;
		const before = known?.version;
		const next = (await response.json()) as Installed;
		versions.known = next;
		await listen();
		// L'interface change avec le serveur.
		if (next.last?.state === 'done' && next.version !== before) location.reload();
	}

	async function search() {
		searching = true;
		problem = null;
		try {
			const published = await read<Published>('updates/published');
			if (versions.known) versions.known = { ...versions.known, published };
		} catch {
			problem = t('Genkano n’a pas pu joindre GitHub. Vérifie sa connexion à Internet.');
		}
		searching = false;
	}

	async function change(wanted: 'update' | 'rollback') {
		sending = true;
		problem = await request('POST', 'updates', { wanted });
		await load();
		asked = undefined;
		sending = false;
	}
</script>

<svelte:head><title>{t('Mises à jour')} · Genkano</title></svelte:head>

<main>
	<PageHeader title={t('Mises à jour')} />
	<Notices />

	{#if simulated}
		<p>{t('La maison simulée ne se met pas à jour d’ici.')}</p>
	{:else if connection.status !== 'connecting' && !admin}
		<p>{t('Seul un administrateur peut mettre Genkano à jour.')}</p>
	{:else if unread && !known}
		<p role="alert">{t('La version de Genkano n’a pas pu être lue.')}</p>
	{:else if known}
		{#if running}
			<section class="card" aria-label={t('Avancement')} aria-live="polite">
				<h2>
					{last?.wanted === 'rollback'
						? t('Retour à la version d’avant')
						: t('Mise à jour en cours')}
				</h2>
				<ol>
					{#each steps as [step, name], index (step)}
						<li
							class={{ done: index < reached, current: index === reached }}
							aria-current={index === reached ? 'step' : undefined}
						>
							<span class="mark">
								{#if index < reached}
									<Icon name="check" />
								{:else if index === reached}
									<Spinner />
								{/if}
							</span>
							{name}
						</li>
					{/each}
				</ol>
				<p>
					{away
						? t('Genkano redémarre. Cette page revient toute seule.')
						: t(
								'La maison reste en marche jusqu’au redémarrage. Si la nouvelle version ne démarre pas, l’ancienne revient avec ses données.'
							)}
				</p>
				{@render detail(t('Détail en direct'), true)}
			</section>
		{:else}
			<section class="card" aria-label={t('Version installée')}>
				<h2>Genkano {known.version}</h2>
				{#if watched && last?.state === 'failed'}
					<p role="alert">
						{t('Le changement de version a échoué. Genkano {version} est toujours en marche.', {
							version: known.version
						})}
					</p>
				{/if}
				{#if known.published?.newer}
					<p>
						<strong>
							{t('Genkano {version} est disponible.', { version: known.published.version })}
						</strong>
						<a href={known.published.page} target="_blank" rel="noreferrer">
							{t('Ce qui change')}
						</a>
					</p>
				{:else if known.published}
					<p>{t('C’est la dernière version.')}</p>
				{:else}
					<p>{t('Genkano cherche une nouvelle version une fois par jour sur GitHub.')}</p>
				{/if}
				{#if problem}<p role="alert">{problem}</p>{/if}

				{#if known.published?.newer && !known.automatic}
					<p>
						{t(
							'Cette installation se met à jour depuis sa machine : « sudo genkanoctl update », la nouvelle image avec Docker, ou le nouveau paquet sous Debian.'
						)}
					</p>
				{/if}
				{#if asked === 'update' && known.published}
					<p>
						{t(
							'La maison est d’abord copiée, puis Genkano redémarre. L’interface et les automatisations s’arrêtent quelques secondes.'
						)}
					</p>
					<div class="gestures">
						<Button
							disabled={sending}
							aria-busy={sending}
							confirm={t('Installer Genkano {version} et redémarrer.', {
								version: known.published.version
							})}
							onclick={() => change('update')}
						>
							{#if sending}<Spinner />{/if}{t('Installer et redémarrer')}
						</Button>
						<Button variant="outlined" disabled={sending} onclick={() => (asked = undefined)}>
							{t('Annuler')}
						</Button>
					</div>
				{:else}
					<div class="gestures">
						{#if known.published?.newer && known.automatic}
							<Button disabled={sending} onclick={() => (asked = 'update')}>
								{t('Mettre à jour')}
							</Button>
						{/if}
						<Button variant="outlined" aria-busy={searching} disabled={searching} onclick={search}>
							{#if searching}
								<Spinner />
								{t('Recherche en cours')}
							{:else}
								{t('Chercher maintenant')}
							{/if}
						</Button>
					</div>
				{/if}
			</section>

			{#if known.previous && known.automatic}
				<section class="card" aria-label={t('Version d’avant')}>
					<h2>{t('Version d’avant')}</h2>
					<p>
						{t('Genkano {version} est gardé, au cas où la nouvelle version ne convient pas.', {
							version: known.previous.version
						})}
						{#if known.previous.restores}
							{t(
								'Il ne lit pas les données actuelles : la maison redeviendra celle d’avant la mise à jour. L’état actuel reste copié sur la machine.'
							)}
						{/if}
					</p>
					<div class="gestures">
						{#if asked === 'rollback'}
							<Button
								disabled={sending}
								aria-busy={sending}
								confirm={t('Revenir à Genkano {version} et redémarrer.', {
									version: known.previous.version
								})}
								onclick={() => change('rollback')}
							>
								{#if sending}<Spinner />{/if}{t('Revenir et redémarrer')}
							</Button>
							<Button variant="outlined" disabled={sending} onclick={() => (asked = undefined)}>
								{t('Annuler')}
							</Button>
						{:else}
							<Button variant="outlined" disabled={sending} onclick={() => (asked = 'rollback')}>
								{t('Revenir à la version {version}', { version: known.previous.version })}
							</Button>
						{/if}
					</div>
				</section>
			{/if}

			{#if story.length > 0}
				<section class="card" aria-label={t('Dernier changement de version')}>
					{@render detail(
						last?.state === 'failed'
							? t('Détail du dernier changement de version, qui a échoué')
							: t('Détail du dernier changement de version'),
						last?.state === 'failed'
					)}
				</section>
			{/if}
		{/if}
	{/if}
</main>

{#snippet detail(title: string, open: boolean)}
	{#if story.length > 0}
		<details {open}>
			<summary>{title}</summary>
			<LogList brief lines={story} label={title} />
		</details>
	{/if}
{/snippet}

<style>
	main {
		display: grid;
		gap: var(--space-5);
		max-width: 48rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	.card {
		display: grid;
		gap: var(--space-3);
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	h2,
	p {
		margin: 0;
	}

	a {
		color: inherit;
	}

	.gestures {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	summary {
		font-weight: var(--strong);
		cursor: pointer;
	}

	details[open] summary {
		margin-bottom: var(--space-3);
	}

	ol {
		display: grid;
		gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: flex;
		align-items: center;
		gap: var(--space-3);
	}

	.mark {
		display: grid;
		place-items: center;
		width: 1.75rem;
		height: 1.75rem;
		border: var(--line) solid var(--edge);
		border-radius: 50%;
	}

	.mark :global(svg) {
		width: 1rem;
		height: 1rem;
	}

	.done .mark {
		border-color: var(--action);
		background: var(--action);
		color: var(--on-action);
	}

	.current {
		font-weight: var(--strong);
	}

	/* Le rond qui tourne prend la place du cercle. */
	.current .mark {
		border: 0;
		font-size: var(--text-heading);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
