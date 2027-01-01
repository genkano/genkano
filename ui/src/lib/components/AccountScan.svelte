<script lang="ts">
	import { scanned } from '#lib/api.ts';
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import type { Squares } from '#lib/model.ts';
	import QrCode from './QrCode.svelte';

	interface Props {
		/** L'adresse du compte. */
		path: string;
		code: Squares;
		/** Ce que l'extension dit d'en faire. */
		text?: string;
		/** Le compte est relié, ou un problème l'empêche. */
		onend: (problem: string | null) => void;
	}

	let { path, code, text, onend }: Props = $props();

	/** Entre deux questions au serveur, en millisecondes. */
	const PAUSE = 3000;

	// Demande si le code est balayé, tant qu'il est à l'écran.
	$effect(() => {
		let stopped = false;
		let timer: ReturnType<typeof setTimeout>;
		async function check() {
			const answer = await scanned(path);
			if (stopped) return;
			if (answer.waiting) timer = setTimeout(check, PAUSE);
			else onend(answer.problem);
		}
		timer = setTimeout(check, PAUSE);
		return () => {
			stopped = true;
			clearTimeout(timer);
		};
	});
</script>

<p>
	{text ? said(text) : t('Balaie ce code avec l’application du service, puis accepte la demande.')}
</p>
<QrCode {code} label={t('Code QR à balayer avec l’application')} />
<p role="status">{t('En attente de ton accord.')}</p>
