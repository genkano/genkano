<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { read, Refused, request, SERVICE_PATIENCE } from '#lib/api.ts';
	import type { FoundPeer } from '#lib/model.ts';
	import Button from './Button.svelte';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	interface Props {
		/** L'extension qui relie ces appareils, et son nom. */
		extension: string;
		name: string;
		/** Ces appareils demandent un accord sur leur écran. */
		consent: boolean;
		/** Ces appareils se joignent par un relais Bluetooth. */
		bluetooth: boolean;
		/** L'ajout commence : ce qui est déjà là n'est pas nouveau. */
		onstart: () => void;
		onclose: () => void;
	}

	let { extension, name, consent, bluetooth, onstart, onclose }: Props = $props();

	let host = $state('');
	/** Vide, l'appareil porte le nom de son adresse. */
	let title = $state('');
	let searching = $state(false);
	let found = $state<FoundPeer[]>();
	let problem = $state<string | null>(null);

	const label = (peer: FoundPeer) => (peer.model ? `${peer.name} (${peer.model})` : peer.name);

	async function search() {
		searching = true;
		problem = null;
		try {
			const peers = await read<FoundPeer[]>(
				`extensions/${extension}/peers/found`,
				SERVICE_PATIENCE
			);
			found = peers.filter(({ added }) => !added);
		} catch (error) {
			problem =
				error instanceof Refused && error.message
					? error.message
					: t('La recherche n’a pas abouti. Écris l’adresse à la main.');
		}
		searching = false;
	}

	function choose(peer: FoundPeer) {
		host = peer.host;
		title = peer.name;
	}

	async function add() {
		onstart();
		const refused = await request('POST', `extensions/${extension}/peers`, { host, name: title });
		if (!refused) onclose();
		return refused;
	}
</script>

<h2>{t('Ajoute un appareil {name}', { name })}</h2>
<p>
	{#if bluetooth}
		{t(
			'Il doit être allumé, près d’un relais Bluetooth ESPHome, et libre : ferme son application sur les téléphones.'
		)}
	{:else}
		{t('Il doit être allumé et sur le réseau de la maison.')}
	{/if}
	{#if consent}{t('Il demandera ensuite ton accord sur son écran.')}{/if}
</p>
<div>
	<Button variant="outlined" aria-busy={searching} disabled={searching} onclick={search}>
		{#if searching}
			{t('Recherche en cours')}
		{:else}
			{bluetooth ? t('Chercher par Bluetooth') : t('Chercher sur le réseau')}
		{/if}
	</Button>
</div>
<div class="found" role="status">
	{#if problem}
		<p>{problem}</p>
	{:else if found?.length === 0}
		<p>{t('Aucun nouvel appareil ne s’est présenté. Écris son adresse à la main.')}</p>
	{:else if found}
		<ul>
			{#each found as peer (peer.host)}
				<li>
					<Button
						variant={peer.host === host ? 'filled' : 'outlined'}
						aria-pressed={peer.host === host}
						onclick={() => choose(peer)}
					>
						{t('Choisir {name}', { name: label(peer) })}
					</Button>
				</li>
			{/each}
		</ul>
	{/if}
</div>
<Form action={t('Ajouter l’appareil')} onsubmit={add}>
	<Field
		label={t('Adresse')}
		hint={bluetooth
			? t('Par exemple c0:ff:ee:00:11:22')
			: t('Par exemple 192.168.1.40 ou salon.local')}
		autocomplete="off"
		autocapitalize="none"
		spellcheck="false"
		bind:value={host}
	/>
	<Field
		label={t('Nom dans la maison')}
		hint={bluetooth ? t('Par exemple Machine à café') : t('Par exemple Télé du salon')}
		autocomplete="off"
		maxlength={60}
		required={false}
		bind:value={title}
	/>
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
