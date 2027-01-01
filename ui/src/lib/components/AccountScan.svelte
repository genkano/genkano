<script lang="ts">
	import { ask, scanned } from '#lib/api.ts';
	import { t } from '#lib/i18n/index.ts';
	import type { Squares } from '#lib/model.ts';
	import Field from './Field.svelte';
	import Form from './Form.svelte';
	import QrCode from './QrCode.svelte';

	interface Props {
		/** L'adresse du compte. */
		path: string;
		/** Le compte est relié. */
		onlinked: () => Promise<void>;
	}

	let { path, onlinked }: Props = $props();

	/** Entre deux questions au serveur, en millisecondes. */
	const PAUSE = 3000;

	let user = $state('');
	let code = $state.raw<Squares>();
	let problem = $state<string | null>(null);

	async function begin() {
		problem = null;
		const begun = await ask<Squares>(path, { user_code: user });
		if ('problem' in begun) return begun.problem;
		code = begun.answer;
		return null;
	}

	// Demande si le code est balayé, tant qu'il est à l'écran.
	$effect(() => {
		if (!code) return;
		let stopped = false;
		let timer: ReturnType<typeof setTimeout>;
		async function check() {
			const answer = await scanned(path);
			if (stopped) return;
			if (answer.waiting) {
				timer = setTimeout(check, PAUSE);
				return;
			}
			problem = answer.problem;
			code = undefined;
			if (!problem) await onlinked();
		}
		timer = setTimeout(check, PAUSE);
		return () => {
			stopped = true;
			clearTimeout(timer);
		};
	});
</script>

{#if code}
	<ol>
		<li>{t('Dans l’application, touche le + en haut à droite, puis le lecteur de code.')}</li>
		<li>{t('Balaie ce code, puis accepte la demande.')}</li>
	</ol>
	<QrCode {code} label={t('Code QR à balayer avec l’application')} />
	<p role="status">
		{t(
			'En attente de ton accord. La demande peut nommer Home Assistant : c’est la porte que Tuya ouvre aux maisons comme la tienne.'
		)}
	</p>
{:else}
	<p>
		{t(
			'Ouvre cette page sur un autre écran que ton téléphone : tu y balaieras un code avec l’application Smart Life ou Tuya Smart.'
		)}
	</p>
	<Form action={t('Afficher le code QR')} onsubmit={begin}>
		<Field
			label={t('Code d’utilisateur')}
			hint={t(
				'Dans l’application : Moi, la roue en haut à droite, Compte et sécurité, puis Code d’utilisateur, tout en bas.'
			)}
			autocomplete="off"
			autocapitalize="none"
			spellcheck="false"
			bind:value={user}
		/>
	</Form>
{/if}
{#if problem}<p role="alert">{problem}</p>{/if}

<style>
	ol {
		display: grid;
		gap: var(--space-2);
		margin: 0;
		padding-inline-start: var(--space-5);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
