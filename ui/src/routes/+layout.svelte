<script lang="ts">
	import { onMount } from 'svelte';
	import '@fontsource-variable/lexend';
	import '#lib/styles/tokens.css';
	import '#lib/styles/base.css';
	import favicon from '#lib/assets/favicon.svg';
	import Welcome from '#lib/components/Welcome.svelte';
	import { Connection, setConnection } from '#lib/connection.svelte.ts';
	import { paint } from '#lib/theme.ts';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const connection = new Connection();
	setConnection(connection);
	onMount(() => connection.open());

	const theme = $derived(connection.draft ?? connection.live.theme);
	$effect(() => {
		if (theme) paint(theme, theme === connection.live.theme);
	});
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
</svelte:head>

{#if connection.locked}
	<Welcome />
{:else}
	{@render children()}
{/if}
