<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { read, request } from '#lib/api.ts';
	import { unlocking } from '#lib/automation.ts';
	import { Clock } from '#lib/clock.svelte.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { lampsOf, litRooms, summary } from '#lib/lighting.ts';
	import { shownOf } from '#lib/live.ts';
	import type { Numbered, Room, Scene } from '#lib/model.ts';
	import { climateOf } from '#lib/room.ts';
	import { getWall } from '#lib/wall.svelte.ts';
	import { clock, fitTogether } from '#lib/wall.ts';
	import BoardGrid from './BoardGrid.svelte';
	import Button from './Button.svelte';
	import Choice from './Choice.svelte';
	import FloorPlan from './FloorPlan.svelte';
	import Icon from './Icon.svelte';
	import Link from './Link.svelte';
	import Notices from './Notices.svelte';

	const connection = getConnection();
	const wall = getWall();
	const { live, ready, status } = $derived(connection);
	const time = new Clock();
	const shown = $derived(clock(time.now));

	const floors = $derived(live.home.floors);
	const lamps = $derived(lampsOf(live));
	const lit = $derived(litRooms(live));
	let chosen = $state<string>();
	const floor = $derived(floors.find(({ id }) => id === chosen) ?? floors[0]);

	let width = $state(0);
	let height = $state(0);
	/** Presque l'espace entre deux étages et la ligne de leur nom. */
	const GAP = 24;
	const NAME = 36;
	const together = $derived(
		fitTogether(
			{ width, height: height - NAME, gap: GAP },
			floors.map((floor) => floor.width / floor.length)
		)
	);
	const visible = $derived(together ? floors : floor ? [floor] : []);
	/** Un tableau supprimé laisse sa place au plan. */
	const board = $derived(connection.boards?.find(({ id }) => id === wall.settings.board));

	let scenes = $state.raw<Numbered<Scene>[]>([]);
	let applying = $state<number>();

	// Aussi après une coupure : une autre personne a pu les changer.
	$effect(() => {
		if (status !== 'open' || wall.resting) return;
		void connection.loadBoards();
		read<Numbered<Scene>[]>('scenes')
			.then((known) => (scenes = known))
			.catch(() => {});
	});

	// Après un repos, l'écran repart du premier étage.
	$effect(() => {
		if (wall.resting) chosen = undefined;
	});

	const climate = (room: Room) =>
		climateOf(
			live,
			shownOf(live).filter(({ placement }) => placement?.room === room.id)
		)[0];

	async function apply(scene: number) {
		if (applying !== undefined) return;
		applying = scene;
		live.problem = await request('POST', `scenes/${scene}/run`);
		applying = undefined;
	}

	function turnOff() {
		for (const lamp of lamps) if (lamp.available && lamp.on) connection.power(lamp.id, false);
	}
</script>

<main>
	<div class="side">
		<header>
			<h1><time>{shown.time}</time></h1>
			<p class="date">{shown.date}</p>
			<p aria-live="polite">
				{status === 'connecting' ? t('Connexion à la maison') : floor ? summary(lit) : ''}
			</p>
		</header>
		<Notices />
		{#if !board && !together && floors.length > 1}
			<Choice
				label={t('Étage affiché')}
				quiet
				options={floors.map(({ id, name }) => ({ value: id, name }))}
				value={floor?.id}
				onchange={(id) => (chosen = id)}
			/>
		{/if}
		<div class="gestures">
			{#each scenes as { id, name, commands } (id)}
				<Button
					class="gesture"
					aria-label={t('Appliquer {name}', { name })}
					confirm={unlocking({ name, commands })}
					aria-busy={applying === id}
					disabled={!ready}
					onclick={() => apply(id)}
				>
					<Icon name="scene" /><span>{name}</span>
				</Button>
			{/each}
			{#if lamps.length > 0}
				<Button class="gesture" disabled={!ready || lit === 0} onclick={turnOff}>
					<Icon name="lamp" /><span>{t('Tout éteindre')}</span>
				</Button>
			{/if}
		</div>
		<Link class="settings" href="/apparence/">{t('Réglages de cet écran')}</Link>
	</div>

	<div
		class={['view', { scroll: board }]}
		bind:clientWidth={width}
		bind:clientHeight={height}
		style:--total={visible.reduce((sum, { width, length }) => sum + width / length, 0)}
		style:--count={visible.length}
	>
		{#if board}
			<BoardGrid cards={board.cards} known={{ home: live.home, scenes, cards: live.cards }} />
		{:else}
			{#each visible as floor (floor.id)}
				<div class="plan" style:--ratio={floor.width / floor.length}>
					{#if visible.length > 1}<p class="name">{floor.name}</p>{/if}
					<FloorPlan
						{floor}
						{lamps}
						{ready}
						note={climate}
						ontoggle={(room, on) => connection.light(room.id, on)}
					/>
				</div>
			{:else}
				{#if ready}<p>{t('Le plan de la maison n’est pas encore dessiné.')}</p>{/if}
			{/each}
		{/if}
	</div>
</main>

<style>
	main {
		display: grid;
		grid-template-rows: auto minmax(0, 1fr);
		gap: var(--space-5);
		height: 100dvh;
		padding: var(--space-5);
		overflow: hidden;
	}

	.side {
		display: flex;
		flex-direction: column;
		gap: var(--space-4);
		min-width: 0;
		min-height: 0;
	}

	h1 {
		font-size: var(--text-clock);
		font-variant-numeric: tabular-nums;
		letter-spacing: -0.03em;
		line-height: 1;
	}

	.date {
		margin-top: var(--space-2);
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.gestures {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(11rem, 1fr));
		gap: var(--space-2);
		overflow-y: auto;
	}

	.gestures :global(.gesture) {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		min-width: 0;
		min-height: calc(var(--touch) + var(--space-3));
		padding: var(--space-2) var(--space-4);
		border: 0;
		border-radius: var(--radius);
		background: var(--paper);
		color: inherit;
		font-weight: var(--strong);
		line-height: 1.2;
		text-align: start;
		overflow-wrap: anywhere;
		transition: background var(--fast) var(--ease);
	}

	.gestures :global(.gesture svg) {
		flex: none;
	}

	.gestures :global(.gesture:active) {
		background: var(--floor);
	}

	.gestures :global(.gesture[data-disabled]) {
		opacity: 0.5;
	}

	.gestures :global(.gesture[aria-busy='true']) {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	/* Debout, le lien rejoint l'heure, et le plan garde la hauteur. */
	.side :global(.settings) {
		position: absolute;
		top: var(--space-5);
		right: var(--space-5);
		display: flex;
		align-items: center;
		min-height: var(--touch);
		font-size: var(--text-s);
	}

	.view {
		--name: 0rem;
		display: flex;
		align-items: center;
		justify-content: center;
		gap: var(--space-5);
		min-width: 0;
		min-height: 0;
		container-type: size;
	}

	.view:has(.name) {
		--name: calc(1.5rem + var(--space-3));
	}

	.scroll {
		display: block;
		overflow-y: auto;
		overscroll-behavior: contain;
	}

	/* Les plans les plus grands qui tiennent dans la place libre, à la même hauteur. */
	.plan {
		--edges: calc(2 * var(--gap));
		--wide: calc(100cqw - (var(--count) - 1) * var(--space-5) - var(--count) * var(--edges));
		--high: min(calc(100cqh - var(--name) - var(--edges)), calc(var(--wide) / var(--total)));
		flex: none;
		width: calc(var(--high) * var(--ratio) + var(--edges));
	}

	.name {
		margin-bottom: var(--space-3);
		font-weight: var(--strong);
		line-height: 1.5rem;
	}

	/* À lire de loin, sauf sur une petite tablette où les pièces sont trop petites. */
	@media (min-width: 64rem) or (min-height: 64rem) {
		.plan {
			--text-s: var(--text-m);
		}
	}

	/* Un téléphone fait défiler la page. */
	@media (max-width: 40rem) and (orientation: portrait) {
		main {
			grid-template-rows: auto auto;
			height: auto;
			min-height: 100dvh;
		}

		.view {
			container-type: inline-size;
		}

		.scroll {
			overflow: visible;
		}

		.plan {
			--high: calc(var(--wide) / var(--total));
		}
	}

	@media (orientation: landscape) {
		main {
			grid-template-rows: minmax(0, 1fr);
			grid-template-columns: 17rem minmax(0, 1fr);
		}

		.gestures {
			grid-template-columns: minmax(0, 1fr);
		}

		.side :global(.settings) {
			position: static;
			margin-top: auto;
		}
	}
</style>
