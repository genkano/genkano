<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { ask, read, request } from '#lib/api.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Pairing, Session } from '#lib/model.ts';
	import Button from './Button.svelte';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	/** L'espace blanc autour du code QR, sans lequel un téléphone ne le lit pas. */
	const QUIET = 4;

	const connection = getConnection();
	const active = $derived(connection.account?.second_factor ?? false);

	/** Ce qui attend le mot de passe. */
	let asked = $state<'pair' | 'remove'>();
	let pairing = $state.raw<Pairing>();
	let password = $state('');
	let code = $state('');
	let done = $state('');

	function begin(what: typeof asked) {
		asked = what;
		password = code = done = '';
		pairing = undefined;
	}

	/** Relit le compte, sans couper la connexion à la maison. */
	async function reload() {
		try {
			connection.session = await read<Session>('session');
		} catch {
			// La coupure est déjà annoncée, et la reconnexion relira le compte.
		}
	}

	async function pair() {
		const result = await ask<Pairing>('second-factor', { password });
		if ('problem' in result) return result.problem;
		begin(undefined);
		pairing = result.answer;
		return null;
	}

	async function activate() {
		const refused = await request('PUT', 'second-factor', { code });
		if (refused) return refused;
		await reload();
		begin(undefined);
		done = t('Double authentification active.');
		return null;
	}

	async function remove() {
		const refused = await request('DELETE', 'second-factor', { password });
		if (refused) return refused;
		await reload();
		begin(undefined);
		done = t('Double authentification désactivée.');
		return null;
	}
</script>

<h2>{t('Double authentification')}</h2>
<p>
	{active
		? t(
				'Active. Hors de la maison, un code de ton téléphone est demandé en plus du mot de passe. À la maison, le mot de passe suffit.'
			)
		: t(
				'Hors de la maison, un code de ton téléphone est demandé en plus du mot de passe. Sans elle, ce compte ne s’ouvre que depuis le réseau de la maison.'
			)}
</p>

{#if pairing}
	{const side = $derived(pairing.size + 2 * QUIET)}
	<p>
		{t(
			'Lis ce code avec une application d’authentification, comme Google Authenticator, 1Password ou Mots de passe d’Apple. Écris ensuite les six chiffres qu’elle montre.'
		)}
	</p>
	<svg viewBox="{-QUIET} {-QUIET} {side} {side}" role="img" aria-label={t('Code QR à lire')}>
		<path d={pairing.path} />
	</svg>
	<p>
		{t('Ou recopie cette clé dans l’application :')}
		<code>{pairing.secret.replace(/(.{4})(?!$)/g, '$1 ')}</code>
	</p>
	<Form action={t('Activer')} onsubmit={activate}>
		<Field
			label={t('Code à six chiffres')}
			inputmode="numeric"
			autocomplete="one-time-code"
			bind:value={code}
		/>
	</Form>
	<div>
		<Button variant="outlined" onclick={() => begin(undefined)}>{t('Annuler')}</Button>
	</div>
{:else if asked}
	<Form
		action={asked === 'pair' ? t('Continuer') : t('Désactiver')}
		onsubmit={asked === 'pair' ? pair : remove}
	>
		<Field
			label={t('Ton mot de passe')}
			type="password"
			autocomplete="current-password"
			bind:value={password}
		/>
	</Form>
	<div>
		<Button variant="outlined" onclick={() => begin(undefined)}>{t('Annuler')}</Button>
	</div>
{:else}
	<div class="gestures">
		<Button variant={active ? 'outlined' : 'filled'} onclick={() => begin('pair')}>
			{active ? t('Changer de téléphone') : t('Activer la double authentification')}
		</Button>
		{#if active}
			<Button variant="outlined" onclick={() => begin('remove')}>
				{t('Désactiver la double authentification')}
			</Button>
		{/if}
	</div>
{/if}
<p class="done" role="status">{done}</p>

<style>
	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	svg {
		width: 100%;
		max-width: 15rem;
		border-radius: var(--radius);
		/* Toujours sombre sur clair : certaines applications ne lisent pas l'inverse. */
		background: var(--lamp-white);
		fill: var(--on-light);
		shape-rendering: crispEdges;
	}

	code {
		display: block;
		font-weight: var(--strong);
		overflow-wrap: anywhere;
	}

	.gestures {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	.done {
		font-weight: var(--strong);
	}

	.done:empty {
		display: none;
	}
</style>
