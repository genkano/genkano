<script lang="ts">
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import ScreenView from '#lib/components/ScreenView.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { wantedScreen } from '#lib/screen.ts';

	const connection = getConnection();

	// L'adresse complète n'existe que dans le navigateur, pas à la compilation.
	const wanted = $derived(browser ? wantedScreen(page.url.searchParams) : undefined);
	const screen = $derived(
		connection.live.screens.find(
			({ extension, id }) => extension === wanted?.extension && id === wanted.id
		)
	);
</script>

<svelte:head><title>{screen?.title ?? 'Écran'} · Rusty Home</title></svelte:head>

{#if screen}
	{#key `${screen.extension} ${screen.id}`}<ScreenView {screen} />{/key}
{:else}
	<main>
		<PageHeader title="Écran" />
		<Notices />
		{#if connection.status !== 'connecting'}
			<p>Cet écran n’est pas disponible. L’extension qui l’apporte est peut-être arrêtée.</p>
		{/if}
	</main>
{/if}

<style>
	main {
		display: grid;
		gap: var(--space-4);
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}
</style>
