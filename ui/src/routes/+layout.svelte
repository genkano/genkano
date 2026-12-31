<script lang="ts">
	import { onMount } from 'svelte';
	import '@fontsource-variable/lexend';
	import '#lib/styles/tokens.css';
	import '#lib/styles/base.css';
	import favicon from '#lib/assets/favicon.svg';
	import { Assistant } from '#lib/agent.svelte.ts';
	import AgentRequest from '#lib/components/AgentRequest.svelte';
	import Shell from '#lib/components/Shell.svelte';
	import Welcome from '#lib/components/Welcome.svelte';
	import WallFrame from '#lib/components/WallFrame.svelte';
	import { Connection, setConnection } from '#lib/connection.svelte.ts';
	import { setVersions, Versions } from '#lib/versions.svelte.ts';
	import { paint } from '#lib/theme.ts';
	import { setWall, Wall } from '#lib/wall.svelte.ts';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const connection = new Connection();
	setConnection(connection);
	onMount(() => connection.open());

	const wall = new Wall();
	setWall(wall);
	wall.load();

	const versions = new Versions();
	setVersions(versions);
	$effect(() => {
		if (connection.admin && connection.account) return versions.follow();
	});

	const assistant = new Assistant();
	onMount(() => assistant.open());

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
{:else if wall.settings.on}
	<WallFrame>{@render children()}</WallFrame>
{:else}
	<Shell>{@render children()}</Shell>
{/if}
<AgentRequest {assistant} />
