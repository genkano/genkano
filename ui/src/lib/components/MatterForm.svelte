<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import Button from './Button.svelte';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	interface Props {
		/** Le serveur Matter ajoute par Bluetooth un appareil tout neuf. */
		bluetooth: boolean;
		/** L'ajout commence : ce qui est déjà là n'est pas nouveau. */
		onstart: () => void;
		onclose: () => void;
	}

	let { bluetooth, onstart, onclose }: Props = $props();

	let code = $state('');
	let searching = $state(false);

	async function add() {
		onstart();
		searching = true;
		const refused = await request('POST', 'matter', { code });
		searching = false;
		if (!refused) onclose();
		return refused;
	}
</script>

<h2>{t('Saisis le code de l’appareil Matter')}</h2>
{#if bluetooth}
	<p>{t('Branche l’appareil près du serveur Matter. Son code est à côté du logo Matter.')}</p>
{:else}
	<p>
		{t(
			'L’appareil doit déjà être sur le réseau de la maison. Dans l’application qui le pilote, partage-le avec une autre plateforme : elle affiche un code à recopier ici.'
		)}
	</p>
{/if}
<Form action={searching ? t('Recherche en cours') : t('Ajouter l’appareil')} onsubmit={add}>
	<Field
		label={t('Code d’association')}
		hint={t('11 ou 21 chiffres, ou un texte qui commence par MT:')}
		autocomplete="off"
		autocapitalize="characters"
		spellcheck="false"
		disabled={searching}
		bind:value={code}
	/>
	{#if searching}<p role="status">
			{t('Garde l’appareil allumé. Cela peut prendre 3 minutes.')}
		</p>{/if}
</Form>
<Button variant="outlined" disabled={searching} onclick={onclose}>{t('Annuler')}</Button>
