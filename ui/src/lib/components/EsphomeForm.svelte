<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { read, request } from '#lib/api.ts';
	import type { FoundBoard } from '#lib/model.ts';
	import Button from './Button.svelte';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	interface Props {
		/** Les adresses matérielles des appareils déjà ajoutés. */
		known: string[];
		/** L'ajout commence : ce qui est déjà là n'est pas nouveau. */
		onstart: () => void;
		onclose: () => void;
	}

	let { known, onstart, onclose }: Props = $props();

	/** Le port d'ESPHome, sauf réglage contraire. */
	const PORT = 6053;

	/** Un nom ou une adresse, avec son port s'il n'est pas celui d'ESPHome. */
	let place = $state('');
	let key = $state('');
	let searching = $state(false);
	let found = $state<FoundBoard[]>();
	let problem = $state<string | null>(null);
	/** L'appareil choisi dans la liste dit s'il chiffre sa connexion. */
	const chosen = $derived(found?.find((one) => placeOf(one) === place));

	const placeOf = ({ host, port }: Pick<FoundBoard, 'host' | 'port'>) =>
		port === PORT ? host : `${host}:${port}`;

	async function search() {
		searching = true;
		problem = null;
		try {
			const boards = await read<FoundBoard[]>('esphome/found');
			found = boards.filter(({ address }) => !address || !known.includes(address));
		} catch {
			problem = t('La recherche n’a pas abouti. Écris l’adresse à la main.');
		}
		searching = false;
	}

	async function add() {
		// Une adresse IPv6 a plusieurs fois « : », et s'écrit sans port.
		const [, host, port] = /^([^:]+):(\d{1,5})$/.exec(place.trim()) ?? [, place, PORT];
		onstart();
		const refused = await request('POST', 'esphome', { host, port: Number(port), key });
		if (!refused) onclose();
		return refused;
	}
</script>

<h2>{t('Ajoute un appareil ESPHome')}</h2>
<p>
	{t(
		'Il doit être allumé et sur le réseau de la maison. Sa clé de chiffrement est dans son fichier ESPHome, sous « api », puis « encryption ».'
	)}
</p>
<div>
	<Button variant="outlined" aria-busy={searching} disabled={searching} onclick={search}>
		{searching ? t('Recherche en cours') : t('Chercher sur le réseau')}
	</Button>
</div>
<div class="found" role="status">
	{#if problem}
		<p>{problem}</p>
	{:else if found?.length === 0}
		<p>{t('Aucun nouvel appareil ne s’est présenté. Écris son adresse à la main.')}</p>
	{:else if found}
		<ul>
			{#each found as board (placeOf(board))}
				<li>
					<Button
						variant={chosen === board ? 'filled' : 'outlined'}
						aria-pressed={chosen === board}
						onclick={() => (place = placeOf(board))}
					>
						{t('Choisir {name}', { name: board.name })}
					</Button>
				</li>
			{/each}
		</ul>
	{/if}
</div>
<Form action={t('Ajouter l’appareil')} onsubmit={add}>
	<Field
		label={t('Adresse')}
		hint={t('Par exemple 192.168.1.40 ou ecran-salon.local')}
		autocomplete="off"
		autocapitalize="none"
		spellcheck="false"
		bind:value={place}
	/>
	<div data-agent-hidden>
		<Field
			label={t('Clé de chiffrement')}
			hint={chosen?.encrypted
				? t('Cet appareil en demande une : 44 caractères, avec le signe = à la fin')
				: t('44 caractères, avec le signe = à la fin. Vide si l’appareil n’en a pas.')}
			autocomplete="off"
			autocapitalize="none"
			spellcheck="false"
			required={chosen?.encrypted ?? false}
			bind:value={key}
		/>
	</div>
</Form>
<Button variant="outlined" onclick={onclose}>{t('Annuler')}</Button>

<style>
	ul {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	.found:empty {
		display: none;
	}
</style>
