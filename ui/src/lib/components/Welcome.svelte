<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { request, signIn } from '#lib/api.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	const connection = getConnection();
	const setup = $derived(connection.session?.status === 'setup');

	let code = $state('');
	let name = $state('');
	let password = $state('');
	/** Hors de la maison, le serveur demande le code du téléphone. */
	let outside = $state(false);
	let factor = $state('');

	async function enter() {
		if (setup) {
			const problem = await request('POST', 'setup', { code, name, password });
			if (!problem) await connection.restart();
			return problem;
		}
		const { problem, needsCode } = await signIn(name, password, outside ? factor : undefined);
		// La demande du code n'est pas une erreur : le champ qui apparaît l'explique.
		const asking = needsCode && !outside;
		outside ||= needsCode;
		if (!problem) await connection.restart();
		return asking ? null : problem;
	}
</script>

<svelte:head>
	<title>{setup ? t('Premier compte') : t('Connexion')} · Genkano</title>
</svelte:head>

<!-- Un agent IA ne se connecte pas à la place de la personne. -->
<main data-agent-hidden>
	<header>
		<h1>{setup ? t('Bienvenue chez toi') : t('Maison')}</h1>
		<p>
			{setup
				? t('Crée le premier compte. Il pourra dessiner le plan et ajouter les autres personnes.')
				: t('Connecte-toi pour piloter la maison.')}
		</p>
	</header>
	<Form action={setup ? t('Créer mon compte') : t('Me connecter')} onsubmit={enter}>
		{#if setup}
			<Field
				label={t('Code d’installation')}
				hint={t('Il s’affiche dans la fenêtre où Genkano a été lancé.')}
				autocomplete="off"
				autocapitalize="characters"
				spellcheck="false"
				bind:value={code}
			/>
		{/if}
		<Field
			label={t('Nom')}
			autocomplete="username"
			autocapitalize="words"
			maxlength={50}
			bind:value={name}
		/>
		<Field
			label={t('Mot de passe')}
			type="password"
			hint={setup ? t('Au moins 8 caractères.') : undefined}
			minlength={setup ? 8 : undefined}
			autocomplete={setup ? 'new-password' : 'current-password'}
			bind:value={password}
		/>
		{#if outside && !setup}
			<Field
				{@attach (field) => field.focus()}
				label={t('Code à six chiffres')}
				hint={t('Tu es hors de la maison : ouvre ton application d’authentification.')}
				inputmode="numeric"
				autocomplete="one-time-code"
				bind:value={factor}
			/>
		{/if}
	</Form>
</main>

<style>
	main {
		display: grid;
		gap: var(--space-5);
		align-content: center;
		max-width: 26rem;
		min-height: 100dvh;
		margin-inline: auto;
		padding: var(--space-5);
	}

	header p {
		margin-top: var(--space-2);
	}
</style>
