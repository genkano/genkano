<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import type { Place } from '#lib/model.ts';
	import Button from './Button.svelte';
	import Field from './Field.svelte';
	import Form from './Form.svelte';

	let { place, onsaved }: { place: Place | null; onsaved: () => Promise<void> } = $props();

	// svelte-ignore state_referenced_locally
	let latitude = $state(place ? String(place.latitude) : '');
	// svelte-ignore state_referenced_locally
	let longitude = $state(place ? String(place.longitude) : '');
	let problem = $state<string | null>(null);
	let searching = $state(false);

	/** Le navigateur ne donne sa position qu'à une page chiffrée ou locale. */
	const locatable = window.isSecureContext && 'geolocation' in navigator;
	const time_zone = Intl.DateTimeFormat().resolvedOptions().timeZone;

	function locate() {
		problem = null;
		searching = true;
		navigator.geolocation.getCurrentPosition(
			({ coords }) => {
				// Au kilomètre près : le soleil n'en demande pas plus.
				latitude = coords.latitude.toFixed(2);
				longitude = coords.longitude.toFixed(2);
				searching = false;
			},
			() => {
				problem = t('La position n’a pas pu être lue. Écris-la à la main.');
				searching = false;
			},
			{ timeout: 10_000 }
		);
	}

	async function save() {
		const [north, east] = [latitude, longitude].map((text) => Number(text.replace(',', '.')));
		if (Number.isNaN(north) || Number.isNaN(east)) return t('Une coordonnée s’écrit « 48,86 ».');
		const refused = await request('PUT', 'place', { latitude: north, longitude: east, time_zone });
		if (!refused) await onsaved();
		return refused;
	}
</script>

<Form action={t('Enregistrer le lieu')} onsubmit={save}>
	{#if locatable}
		<div>
			<Button variant="outlined" aria-busy={searching} onclick={locate}>
				{t('Utiliser ma position')}
			</Button>
		</div>
	{/if}
	{#if problem}<p role="alert">{problem}</p>{/if}
	<Field
		label={t('Latitude')}
		hint={t('Par exemple 48,86')}
		autocomplete="off"
		bind:value={latitude}
	/>
	<Field
		label={t('Longitude')}
		hint={t('Par exemple 2,35')}
		autocomplete="off"
		bind:value={longitude}
	/>
	<p>{t('Fuseau horaire : {time_zone}, celui de cet appareil.', { time_zone })}</p>
</Form>
