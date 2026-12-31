<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import { read, request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Field from '#lib/components/Field.svelte';
	import Form from '#lib/components/Form.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Account, Remote } from '#lib/model.ts';

	/** Entre deux lectures de l'état. */
	const PACE = 2000;
	const TOKENS = 'https://dash.cloudflare.com/profile/api-tokens';

	const connection = getConnection();
	const { account, admin, session } = $derived(connection);
	const simulated = $derived(session?.status === 'open');

	let known = $state.raw<Remote>();
	let accounts = $state.raw<Account[]>([]);
	let unread = $state(false);
	let problem = $state<string | null>(null);
	let hostname = $state('');
	let token = $state('');
	/** Une personne veut changer un domaine déjà en place. */
	let changing = $state(false);
	/** La fermeture attend une confirmation. */
	let closing = $state(false);

	const kept = $derived(
		accounts.filter(({ second_factor }) => !second_factor).map(({ name }) => name)
	);
	const status = $derived.by(() => {
		if (!known?.hostname) return t('Fermé. La maison ne se joint que depuis son réseau.');
		switch (known.status) {
			case 'stopped':
				return t('Arrêté. Remets l’extension Cloudflare Tunnel en marche dans « Extensions ».');
			case 'preparing':
				return t('Téléchargement du programme de Cloudflare, environ 40 Mo.');
			case 'connecting':
				return t('Connexion à Cloudflare');
			case 'online':
				return t('Ouvert. La maison répond à cette adresse.');
			case 'failing':
				return said(known.problem);
		}
	});

	$effect(() => {
		if (!admin || simulated || !account) return;
		void load();
		void read<Account[]>('accounts').then(
			(list) => (accounts = list),
			() => (unread = true)
		);
		const timer = setInterval(load, PACE);
		return () => clearInterval(timer);
	});

	async function load() {
		try {
			known = await read<Remote>('remote');
			unread = false;
		} catch {
			unread = true;
		}
	}

	async function open() {
		problem = null;
		const refused = await request('PUT', 'remote', { hostname, token });
		if (refused) return refused;
		hostname = token = '';
		changing = false;
		await load();
		return null;
	}

	async function close() {
		closing = false;
		problem = await request('DELETE', 'remote');
		await load();
	}
</script>

<svelte:head><title>{t('Accès à distance')} · Genkano</title></svelte:head>

<main>
	<PageHeader title={t('Accès à distance')} />
	<Notices />

	{#if simulated}
		<p>{t('La maison simulée ne s’ouvre pas à Internet. Il faut de vrais appareils.')}</p>
	{:else if connection.status !== 'connecting' && !admin}
		<p>{t('Seul un administrateur peut régler l’accès à distance.')}</p>
	{:else if admin}
		<p>
			{t(
				'Ouvre la maison de partout, sous ton propre nom de domaine, par un tunnel Cloudflare. Aucun port ne s’ouvre dans la box.'
			)}
		</p>

		{#if unread}<p role="alert">{t('L’état de l’accès n’a pas pu être lu.')}</p>{/if}
		{#if known}
			<section class="card" aria-label={t('État de l’accès')}>
				{#if known.hostname}
					<a href="https://{known.hostname}" target="_blank" rel="noreferrer">{known.hostname}</a>
				{/if}
				<p class="status" role="status">{status}</p>
				{#if known.hostname}
					{#if closing}
						<p>
							{t(
								'L’adresse ne répondra plus. Le tunnel et le nom restent chez Cloudflare, où tu peux les effacer.'
							)}
						</p>
					{/if}
					<div class="gestures">
						{#if closing}
							<Button confirm={t('Fermer l’accès à la maison depuis Internet.')} onclick={close}>
								{t('Fermer l’accès')}
							</Button>
							<Button variant="outlined" onclick={() => (closing = false)}>{t('Garder')}</Button>
						{:else}
							<Button variant="outlined" onclick={() => (changing = !changing)}>
								{changing ? t('Garder ce domaine') : t('Changer de domaine')}
							</Button>
							<Button variant="outlined" onclick={() => (closing = true)}>
								{t('Fermer l’accès à distance')}
							</Button>
						{/if}
					</div>
				{/if}
				{#if problem}<p role="alert">{problem}</p>{/if}
			</section>
		{/if}

		{#if kept.length > 0}
			<section data-agent-hidden>
				<h2>{t('Qui peut entrer')}</h2>
				<p>
					{t(
						'De dehors, il faut un mot de passe et le code d’un téléphone. Ces personnes ne l’ont pas encore activé, et n’entreront que de la maison : {names}.',
						{ names: kept.join(', ') }
					)}
				</p>
				<p>
					<a href="/comptes/">{t('Activer la double authentification')}</a>
				</p>
			</section>
		{/if}

		{#if known && (!known.hostname || changing)}
			<section>
				<h2>{known.hostname ? t('Un autre domaine') : t('Choisir ton domaine')}</h2>
				<ol>
					<li>
						{t('Ton domaine doit être dans ton compte Cloudflare. Un compte gratuit suffit.')}
					</li>
					<li>
						{t('Crée un jeton personnalisé chez Cloudflare, avec ces trois droits :')}
						<ul>
							<li>{t('Compte, Cloudflare Tunnel, Modifier')}</li>
							<li>{t('Zone, DNS, Modifier')}</li>
							<li>{t('Zone, Zone, Lire')}</li>
						</ul>
						<a href={TOKENS} target="_blank" rel="noreferrer">
							{t('Ouvrir les jetons de Cloudflare')}
						</a>
					</li>
					<li>{t('Écris ici le nom voulu et colle le jeton.')}</li>
				</ol>
				<!-- Un agent IA n'ouvre pas la maison, et ne voit pas le jeton. -->
				<div data-agent-hidden>
					<Form action={t('Ouvrir l’accès')} onsubmit={open}>
						<Field
							label={t('Nom de domaine')}
							hint={t('Par exemple maison.example.com, un seul niveau sous ton domaine')}
							autocomplete="off"
							autocapitalize="none"
							spellcheck="false"
							inputmode="url"
							bind:value={hostname}
						/>
						<Field
							label={t('Jeton Cloudflare')}
							type="password"
							hint={t(
								'Il sert une fois, et Genkano ne le garde pas. Tu peux l’effacer chez Cloudflare ensuite.'
							)}
							autocomplete="off"
							bind:value={token}
						/>
					</Form>
				</div>
			</section>
		{/if}

		<p class="note">
			{t(
				'Cloudflare chiffre la connexion jusqu’à la maison, mais peut voir ce qui y passe, mots de passe compris.'
			)}
		</p>
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-5);
		max-width: 36rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	section {
		display: grid;
		gap: var(--space-3);
	}

	.card {
		padding: var(--space-4) var(--space-5);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	.card a {
		font-size: var(--text-l);
		font-weight: var(--strong);
		overflow-wrap: anywhere;
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	ol,
	ul {
		display: grid;
		gap: var(--space-2);
		margin: 0;
		padding-left: var(--space-5);
	}

	ul {
		margin-block: var(--space-2);
	}

	.gestures {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	.note {
		font-size: var(--text-s);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
