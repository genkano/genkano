<script lang="ts">
	import { ask, request, SERVICE_PATIENCE } from '#lib/api.ts';
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import type { AccountState, OnlineAccount, SignInStep, Squares } from '#lib/model.ts';
	import AccountScan from './AccountScan.svelte';
	import Button from './Button.svelte';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	interface Props {
		/** L'identifiant de l'extension. */
		extension: string;
		account: OnlineAccount;
		state: AccountState;
		/** Le compte a changé : la liste est à relire. */
		onchange: () => Promise<void>;
	}

	let { extension, account, state: standing, onchange }: Props = $props();

	const service = $derived(account.service);
	const path = $derived(`extensions/${extension}/account`);

	/** La page où se connecter, préparée pour cette fois. */
	let page = $state<string>();
	let address = $state('');
	/** Ce que la personne écrit, effacé dès que c'est envoyé. */
	let written = $state<Record<string, string>>();
	/** Le code QR à balayer avec l'application du service. */
	let code = $state.raw<Squares>();
	/** Ce que la personne remplit : un formulaire du service, ou les champs de l'extension. */
	const questions = $derived(account.form ?? account.own);
	let forgetting = $state(false);
	let busy = $state(false);
	let problem = $state<string | null>(null);

	async function begin() {
		problem = null;
		if (questions?.fields.length) {
			written = Object.fromEntries(questions.fields.map(({ id }) => [id, '']));
			return;
		}
		busy = true;
		address = '';
		problem = await advance(account.own ? { fields: {} } : null);
		busy = false;
	}

	/** Demande au serveur la suite de la connexion. Rend le problème à montrer. */
	async function advance(body: unknown) {
		const begun = await ask<SignInStep>(path, body, SERVICE_PATIENCE);
		if ('problem' in begun) return begun.problem;
		const next = begun.answer;
		written = undefined;
		if (next?.way === 'page') page = next.url;
		else if (next?.way === 'scan') code = next;
		else await onchange();
		return null;
	}

	async function finish() {
		const refused = await request('PUT', path, { address });
		// L'adresse porte un code : elle ne reste pas à l'écran.
		address = '';
		if (refused) return refused;
		page = undefined;
		await onchange();
		return null;
	}

	async function signIn() {
		if (account.own) return advance({ fields: written });
		const refused = await request('PUT', path, { fields: written });
		if (refused) return refused;
		written = undefined;
		await onchange();
		return null;
	}

	async function scanned(refused: string | null) {
		code = undefined;
		problem = refused;
		if (!refused) await onchange();
	}

	async function cancel() {
		const waiting = code !== undefined;
		page = written = code = undefined;
		// Un code déjà lu par un téléphone ne doit plus rien relier.
		if (waiting) problem = await request('DELETE', `${path}/linking`);
	}

	async function forget() {
		busy = true;
		problem = await request('DELETE', path);
		await onchange();
		busy = forgetting = false;
	}
</script>

<section aria-label={t('Compte {service}', { service })}>
	<h3>{t('Compte {service}', { service })}</h3>
	<p role="status">
		{#if standing === 'linked'}
			{t('Relié.')}
		{:else if standing === 'expired'}
			<strong>{t('{service} n’accepte plus ce compte. Relie-le de nouveau.', { service })}</strong>
		{:else}
			{t('Aucun compte relié. Sans lui, cette extension n’apporte rien.')}
		{/if}
	</p>

	{#if written && questions}
		<!-- Des mots de passe et des clés : un agent IA ne les voit pas. -->
		<div data-agent-hidden>
			{#if questions.help}
				<p>
					<a href={questions.help} target="_blank" rel="noreferrer">
						{account.form
							? t('Obtenir une clé chez {service}', { service })
							: t('Aide de {service}', { service })}
					</a>
				</p>
			{/if}
			<Form action={t('Relier le compte')} onsubmit={signIn}>
				{#each questions.fields as field (field.id)}
					<Field
						label={said(field.label)}
						hint={'hint' in field && field.hint ? said(field.hint) : undefined}
						type={field.secret ? 'password' : 'text'}
						autocomplete="off"
						autocapitalize="none"
						spellcheck="false"
						bind:value={written[field.id]}
					/>
				{/each}
				<p>
					{t(
						'Tout part chez {service}, et rien n’est gardé ici : Genkano ne garde que l’accès au compte.',
						{ service }
					)}
				</p>
			</Form>
		</div>
	{:else if code}
		<!-- Le code QR ouvre le compte à Genkano : un agent IA ne le voit pas. -->
		<div data-agent-hidden>
			<AccountScan {path} {code} text={account.own?.scan} onend={scanned} />
		</div>
	{:else if page && 'redirect' in account}
		<!-- L'adresse porte un code : un agent IA ne la voit pas. -->
		<div data-agent-hidden>
			<ol>
				<li>
					<a href={page} target="_blank" rel="noreferrer">
						{t('Ouvrir la page de connexion {service}', { service })}
					</a>
				</li>
				<li>
					{t(
						'Connecte-toi. Tu arrives ensuite sur une page de {site} : ne choisis rien, et copie toute son adresse.',
						{ site: new URL(account.redirect).hostname }
					)}
				</li>
				<li>{t('Colle-la ici, dans les 15 minutes.')}</li>
			</ol>
			<Form action={t('Relier le compte')} onsubmit={finish}>
				<Field
					label={t('Adresse de la dernière page')}
					hint={t(
						'Elle contient « code= ». Genkano garde l’accès au compte, jamais ton mot de passe.'
					)}
					type="url"
					autocomplete="off"
					autocapitalize="none"
					spellcheck="false"
					bind:value={address}
				/>
			</Form>
		</div>
	{/if}
	{#if problem}<p role="alert">{problem}</p>{/if}

	<div class="buttons">
		{#if page || written || code}
			<Button variant="outlined" onclick={cancel}>
				{t('Annuler la connexion')}
			</Button>
		{:else if forgetting}
			<Button
				confirm={t('Oublier le compte {service}. Ses appareils quittent la maison.', { service })}
				aria-busy={busy}
				disabled={busy}
				onclick={forget}
			>
				{t('Oublier')}
			</Button>
			<Button variant="outlined" onclick={() => (forgetting = false)}>
				{t('Garder le compte')}
			</Button>
		{:else}
			<Button
				variant={standing === 'linked' ? 'outlined' : 'filled'}
				aria-busy={busy}
				disabled={busy}
				onclick={begin}
			>
				{standing === 'linked'
					? t('Relier un autre compte {service}', { service })
					: t('Relier ton compte {service}', { service })}
			</Button>
			{#if standing !== 'missing'}
				<Button variant="outlined" onclick={() => (forgetting = true)}>
					{t('Oublier le compte {service}', { service })}
				</Button>
			{/if}
		{/if}
	</div>
</section>

<style>
	section,
	[data-agent-hidden] {
		display: grid;
		gap: var(--space-3);
	}

	h3 {
		margin: 0;
		padding: 0;
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	ol {
		display: grid;
		gap: var(--space-2);
		margin: 0;
		padding-inline-start: var(--space-5);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}

	.buttons {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-3);
	}
</style>
