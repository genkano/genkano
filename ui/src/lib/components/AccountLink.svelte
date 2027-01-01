<script lang="ts">
	import { ask, request } from '#lib/api.ts';
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import type { AccountState, OnlineAccount } from '#lib/model.ts';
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
	/** La personne relie le compte avec un code QR. */
	let scanning = $state(false);
	let forgetting = $state(false);
	let busy = $state(false);
	let problem = $state<string | null>(null);

	async function begin() {
		if (account.tuya) {
			problem = null;
			scanning = true;
			return;
		}
		if (account.form) {
			problem = null;
			written = Object.fromEntries(account.form.fields.map(({ id }) => [id, '']));
			return;
		}
		busy = true;
		const begun = await ask<{ url: string }>(path, null);
		busy = false;
		address = '';
		problem = 'problem' in begun ? begun.problem : null;
		page = 'answer' in begun ? begun.answer.url : undefined;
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
		const refused = await request('PUT', path, { fields: written });
		if (refused) return refused;
		written = undefined;
		await onchange();
		return null;
	}

	async function linked() {
		scanning = false;
		await onchange();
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

	{#if written && account.form}
		<!-- Des mots de passe et des clés : un agent IA ne les voit pas. -->
		<div data-agent-hidden>
			{#if account.form.help}
				<p>
					<a href={account.form.help} target="_blank" rel="noreferrer">
						{t('Obtenir une clé chez {service}', { service })}
					</a>
				</p>
			{/if}
			<Form action={t('Relier le compte')} onsubmit={signIn}>
				{#each account.form.fields as { id, label, secret } (id)}
					<Field
						label={said(label)}
						type={secret ? 'password' : 'text'}
						autocomplete="off"
						autocapitalize="none"
						spellcheck="false"
						bind:value={written[id]}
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
	{:else if scanning}
		<!-- Le code QR ouvre le compte à Genkano : un agent IA ne le voit pas. -->
		<div data-agent-hidden>
			<AccountScan {path} onlinked={linked} />
		</div>
	{:else if page && !account.form && !account.tuya}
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
		{#if page || written || scanning}
			<Button
				variant="outlined"
				onclick={() => {
					page = written = undefined;
					scanning = false;
				}}
			>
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
