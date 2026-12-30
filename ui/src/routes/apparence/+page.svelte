<script lang="ts">
	import { onMount } from 'svelte';
	import Choice from '#lib/components/Choice.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import ThemeEditor from '#lib/components/ThemeEditor.svelte';
	import WallForm from '#lib/components/WallForm.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { chooseScheme, currentScheme, SCHEMES, type Scheme } from '#lib/theme.ts';
	import { getWall } from '#lib/wall.svelte.ts';

	const connection = getConnection();
	const wall = getWall();
	const theme = $derived(connection.live.theme);

	let scheme = $state<Scheme>();
	onMount(() => {
		scheme = currentScheme();
	});
</script>

<svelte:head><title>Apparence · Rusty Home</title></svelte:head>

<main>
	<div>
		<PageHeader
			title="Apparence"
			back={wall.settings.on ? { href: '/', label: 'Retour à la maison' } : undefined}
		/>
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
		<WallForm />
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

	section {
		display: grid;
		gap: var(--space-5);
		min-width: 0;
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}
</style>
