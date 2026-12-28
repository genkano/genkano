<script lang="ts">
	import { page } from '$app/state';
	import { browser } from '$app/env';
	import DeviceList from '#lib/components/DeviceList.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';

	const connection = getConnection();
	const { live, status, ready } = $derived(connection);

	// L'adresse complète n'existe que dans le navigateur, pas à la compilation.
	const id = $derived(browser ? page.url.searchParams.get('id') : null);
	const room = $derived(
		live.home.floors.flatMap(({ rooms }) => rooms).find((room) => room.id === id)
	);
	const devices = $derived(live.home.devices.filter(({ placement }) => placement?.room === id));
</script>

<svelte:head><title>{room?.name ?? 'Pièce'} · Rusty Home</title></svelte:head>

<main>
	<a href="/">Retour à la maison</a>
	{#if room}
		<h1>{room.name}</h1>
		<Notices />
		{#if devices.length > 0}
			<DeviceList
				{devices}
				{live}
				{ready}
				onpower={(device, on) => connection.power(device.id, on)}
			/>
		{:else}
			<p>Aucun appareil dans cette pièce. <a href="/plan/">Placer un appareil</a></p>
		{/if}
	{:else}
		<h1>{status === 'connecting' ? 'Connexion à la maison' : 'Pièce introuvable'}</h1>
	{/if}
</main>

<style>
	main {
		max-width: 64rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	main > a {
		display: inline-grid;
		min-height: var(--touch);
		place-items: center;
	}

	h1 {
		margin-bottom: var(--space-4);
	}
</style>
