<script lang="ts">
	import { request } from '#lib/api.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	const connection = getConnection();
	const setup = $derived(connection.session?.status === 'setup');

	let code = $state('');
	let name = $state('');
	let password = $state('');

	async function enter() {
		const problem = setup
			? await request('POST', 'setup', { code, name, password })
			: await request('POST', 'session', { name, password });
		if (!problem) await connection.restart();
		return problem;
	}
</script>

<svelte:head><title>{setup ? 'Premier compte' : 'Connexion'} · Rusty Home</title></svelte:head>

<!-- Un agent IA ne se connecte pas à la place de la personne. -->
<main data-agent-hidden>
	<header>
		<h1>{setup ? 'Bienvenue chez toi' : 'Maison'}</h1>
		<p>
			{setup
				? 'Crée le premier compte. Il pourra dessiner le plan et ajouter les autres personnes.'
				: 'Connecte-toi pour piloter la maison.'}
		</p>
	</header>
	<Form action={setup ? 'Créer mon compte' : 'Me connecter'} onsubmit={enter}>
		{#if setup}
			<Field
				label="Code d’installation"
				hint="Il s’affiche dans la fenêtre où Rusty Home a été lancé."
				autocomplete="off"
				autocapitalize="characters"
				spellcheck="false"
				bind:value={code}
			/>
		{/if}
		<Field
			label="Nom"
			autocomplete="username"
			autocapitalize="words"
			maxlength={50}
			bind:value={name}
		/>
		<Field
			label="Mot de passe"
			type="password"
			hint={setup ? 'Au moins 8 caractères.' : undefined}
			minlength={setup ? 8 : undefined}
			autocomplete={setup ? 'new-password' : 'current-password'}
			bind:value={password}
		/>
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
