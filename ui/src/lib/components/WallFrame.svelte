<script lang="ts">
	import type { Snippet } from 'svelte';
	import { goto } from '$app/navigation';
	import { page, updated } from '$app/state';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { dangersOf } from '#lib/room.ts';
	import { getWall } from '#lib/wall.svelte.ts';
	import RestScreen from './RestScreen.svelte';

	/** Sans repos, l'écran revient quand même à la maison après ce temps. */
	const HOME_MIN = 5;

	let { children }: { children: Snippet } = $props();

	const connection = getConnection();
	const wall = getWall();
	const danger = $derived(dangersOf(connection.live).length > 0);

	let timer: ReturnType<typeof setTimeout> | undefined;

	/** Repart de zéro à chaque geste. */
	function touched() {
		clearTimeout(timer);
		timer = setTimeout(idle, (wall.settings.rest || HOME_MIN) * 60_000);
	}

	function idle() {
		if (page.url.pathname !== '/') void goto('/');
		// Un danger reste affiché tant qu'il dure.
		if (wall.settings.rest > 0 && !danger) wall.resting = true;
		else touched();
	}

	function wake() {
		wall.resting = false;
		touched();
	}

	$effect(() => wall.keepAwake());

	// Aussi quand la durée change.
	$effect(() => {
		touched();
		return () => {
			clearTimeout(timer);
			wall.resting = false;
		};
	});

	$effect(() => {
		if (danger && wall.resting) wake();
	});

	// Une tablette reste ouverte des mois : après une mise à jour du serveur, elle prend la nouvelle interface.
	$effect(() => {
		if (connection.status === 'open') void updated.check().catch(() => false);
	});
	$effect(() => {
		if (!updated.current || connection.status !== 'open') return;
		// Une seule fois par heure : un fichier resté en mémoire ne doit pas la recharger sans fin.
		const last = Number(sessionStorage.getItem('reloaded'));
		if (Date.now() - last < 3_600_000) return;
		sessionStorage.setItem('reloaded', String(Date.now()));
		location.reload();
	});
</script>

<svelte:window
	onpointerdown={touched}
	onpointerup={touched}
	onkeydown={touched}
	onwheel={touched}
/>

<div inert={wall.resting}>{@render children()}</div>
{#if wall.resting}<RestScreen onwake={wake} />{/if}
