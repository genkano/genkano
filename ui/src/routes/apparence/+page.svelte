<script lang="ts">
	import { onMount } from 'svelte';
	import Choice from '#lib/components/Choice.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import ThemeEditor from '#lib/components/ThemeEditor.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { chooseScheme, currentScheme, SCHEMES, type Scheme } from '#lib/theme.ts';

	const connection = getConnection();
	const theme = $derived(connection.live.theme);

	let scheme = $state<Scheme>();
	onMount(() => {
		scheme = currentScheme();
	});
</script>

<svelte:head><title>Apparence · Rusty Home</title></svelte:head>

<main>
	<div>
		<header>
			<a href="/" aria-label="Retour à la maison"><Icon name="back" /></a>
			<h1>Apparence</h1>
		</header>
		<Notices />
	</div>

	<section>
		<h2>Cet écran</h2>
		<Choice
			label="Jour ou nuit"
			options={SCHEMES}
			value={scheme}
			onchange={(chosen) => {
				scheme = chosen;
				chooseScheme(chosen);
			}}
		/>
	</section>

	{#if theme && connection.admin}
		<section>
			<h2>Toute la maison</h2>
			<p>Essaie librement : les autres écrans ne changent qu’après l’enregistrement.</p>
			<ThemeEditor saved={theme} />
		</section>
	{/if}

	<p><a href="/systeme/">Voir le système visuel</a></p>
</main>

<style>
	main {
		display: grid;
		gap: var(--space-6);
		max-width: 44rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	header {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		margin-bottom: var(--space-4);
	}

	header a {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-3));
		place-items: center;
	}

	section {
		display: grid;
		gap: var(--space-5);
		min-width: 0;
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--bold);
	}
</style>
