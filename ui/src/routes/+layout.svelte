<script lang="ts">
	import { onMount } from 'svelte';
	import '@fontsource-variable/lexend';
	import '#lib/styles/tokens.css';
	import '#lib/styles/base.css';
	import favicon from '#lib/assets/favicon.svg';
	import { Connection, setConnection } from '#lib/connection.svelte.ts';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const connection = new Connection();
	setConnection(connection);
	onMount(() => connection.open());
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
</svelte:head>

{@render children()}
