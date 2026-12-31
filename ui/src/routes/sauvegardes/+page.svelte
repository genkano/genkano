<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import { read, request, upload } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { fileSize, longMoment } from '#lib/format.ts';
	import type { Backup, Backups } from '#lib/model.ts';

	const KINDS: Record<Backup['kind'], string> = {
		nightly: t('Copie de la nuit'),
		manual: t('Faite à la main'),
		before: t('Juste avant une restauration'),
		imported: t('Ajoutée depuis un fichier'),
		update: t('Juste avant une mise à jour')
	};

	const connection = getConnection();
	const { admin, session } = $derived(connection);
	const simulated = $derived(session?.status === 'open');

	let known = $state.raw<Backups>();
	let unread = $state(false);
	let problem = $state<string | null>(null);
	/** Ce qui est en cours, pour ne pas le demander deux fois. */
	let doing = $state<'copy' | 'import' | 'change'>();
	/** La copie dont la restauration ou l'effacement attend une confirmation. */
	let asked = $state<{ id: string; gesture: 'restore' | 'delete' }>();
	let restarting = $state(false);

	$effect(() => {
		if (admin && !simulated) void load();
	});

	async function load() {
		try {
			known = await read<Backups>('backups');
			unread = false;
		} catch {
			unread = true;
		}
	}

	async function act(what: typeof doing, work: () => Promise<string | null>) {
		if (doing) return;
		doing = what;
		asked = undefined;
		problem = null;
		problem = await work();
		if (!restarting) await load();
		doing = undefined;
	}

	const copy = () => act('copy', () => request('POST', 'backups'));
	const remove = (id: string) => act('change', () => request('DELETE', `backups/${id}`));
	const restore = (id: string) =>
		act('change', async () => {
			const refused = await request('POST', `backups/${id}/restore`);
			restarting = refused === null;
			return refused;
		});

	function add(input: HTMLInputElement) {
		const file = input.files?.[0];
		// Le même fichier peut être choisi de nouveau.
		input.value = '';
		if (file) void act('import', () => upload('backups/import', file));
	}
</script>

<svelte:head><title>{t('Sauvegardes')} · Genkano</title></svelte:head>

<main>
	<PageHeader title={t('Sauvegardes')} />
	<Notices />

	{#if simulated}
		<p>
			{t('La maison simulée n’a pas de sauvegarde. Elles apparaissent avec de vrais appareils.')}
		</p>
	{:else if restarting}
		<p role="status">
			{t(
				'Genkano redémarre avec cette copie. Tu devras te reconnecter, avec le mot de passe de cette copie.'
			)}
		</p>
	{:else if connection.status !== 'connecting' && !admin}
		<p>{t('Seul un administrateur peut gérer les sauvegardes.')}</p>
	{:else if admin}
		<section aria-label={t('Nouvelle copie')}>
			<p>
				{t(
					'Genkano copie la maison chaque nuit : plan, comptes, scènes, automatisations, extensions et historique. Il garde les sept dernières nuits, puis une copie par semaine pendant un mois.'
				)}
			</p>
			<p>
				{t(
					'Ces copies sont sur la même machine : télécharges-en une de temps en temps pour la ranger ailleurs. Les réseaux Zigbee et Matter n’y sont pas ; les clés des appareils ESPHome, du tunnel et de la double authentification y sont.'
				)}
			</p>
			{#if known?.problem}
				<p role="alert">
					{t('La dernière copie de la nuit a échoué. {problem}', { problem: said(known.problem) })}
				</p>
			{/if}
			{#if problem}<p role="alert">{problem}</p>{/if}
			<div class="gestures">
				<Button onclick={copy} disabled={doing !== undefined}>
					{doing === 'copy' ? t('Copie en cours') : t('Copier maintenant')}
				</Button>
				<label class={{ busy: doing !== undefined }} data-agent-hidden>
					<input
						type="file"
						accept=".db"
						disabled={doing !== undefined}
						onchange={(event) => add(event.currentTarget)}
					/>
					{doing === 'import' ? t('Lecture du fichier') : t('Ajouter depuis un fichier')}
				</label>
			</div>
		</section>

		{#if unread}<p role="alert">{t('La liste des copies n’a pas pu être lue.')}</p>{/if}
		{#if known?.backups.length === 0}
			<p>{t('Aucune copie pour l’instant.')}</p>
		{:else if known}
			<ul>
				{#each known.backups as { id, kind, at_ms, size } (id)}
					{const date = $derived(longMoment(at_ms))}
					<li>
						<div class="about">
							<strong>{date}</strong>
							<span>{KINDS[kind]}, {fileSize(size)}</span>
						</div>
						{#if asked?.id === id}
							<p>
								{asked.gesture === 'restore'
									? t(
											'La maison reviendra à {value}, avec ses comptes et ses mots de passe. L’état actuel est d’abord copié, puis Genkano redémarre.',
											{ value: kind === 'imported' ? t('l’état de ce fichier') : t('cette date') }
										)
									: t('Cette copie sera effacée pour toujours.')}
							</p>
							<div class="gestures">
								<Button
									disabled={doing !== undefined}
									confirm={asked.gesture === 'restore'
										? t('Revenir à la maison du {date} et redémarrer.', { date })
										: t('Effacer la copie du {date}.', { date })}
									onclick={() => (asked?.gesture === 'restore' ? restore(id) : remove(id))}
								>
									{asked.gesture === 'restore' ? t('Restaurer et redémarrer') : t('Effacer')}
								</Button>
								<Button variant="outlined" onclick={() => (asked = undefined)}>
									{t('Annuler')}
								</Button>
							</div>
						{:else}
							<div class="gestures">
								<Button
									variant="outlined"
									aria-label={t('Restaurer la copie du {date}', { date })}
									disabled={doing !== undefined}
									onclick={() => (asked = { id, gesture: 'restore' })}
								>
									{t('Restaurer')}
								</Button>
								<!-- Un fichier du serveur, pas une page. -->
								<a
									class="button plain"
									href="/api/v1/backups/{id}"
									download
									data-sveltekit-reload
									data-agent-hidden
									aria-label={t('Télécharger la copie du {date}', { date })}
								>
									{t('Télécharger')}
								</a>
								<Button
									variant="plain"
									aria-label={t('Effacer la copie du {date}', { date })}
									disabled={doing !== undefined}
									onclick={() => (asked = { id, gesture: 'delete' })}
								>
									{t('Effacer')}
								</Button>
							</div>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-5);
		max-width: 48rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	section {
		display: grid;
		gap: var(--space-3);
	}

	.gestures {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2);
	}

	label {
		display: grid;
		align-items: center;
		min-height: var(--touch);
		padding: var(--space-1) var(--space-4);
		border: var(--hairline) solid currentColor;
		border-radius: var(--radius);
		font-weight: var(--strong);
		line-height: 1.2;
		cursor: pointer;
	}

	label:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	.busy {
		opacity: 0.5;
		cursor: default;
	}

	input {
		position: absolute;
		opacity: 0;
		pointer-events: none;
	}

	[role='alert'],
	[role='status'] {
		font-weight: var(--strong);
	}

	ul {
		display: grid;
		gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-3);
		padding: var(--space-4) var(--space-5);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	li p {
		flex-basis: 100%;
	}

	.about {
		flex: 1 1 14rem;
	}

	.about strong {
		display: block;
	}

	.about strong::first-letter {
		text-transform: uppercase;
	}

	.about span {
		display: block;
		font-size: var(--text-s);
	}
</style>
