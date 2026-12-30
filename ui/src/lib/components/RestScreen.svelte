<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { Clock } from '#lib/clock.svelte.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { litRooms, summary } from '#lib/lighting.ts';
	import { clock, restingPlace } from '#lib/wall.ts';

	/** Le premier geste réveille l'écran, sans rien commander. */
	let { onwake }: { onwake: () => void } = $props();

	const connection = getConnection();
	const time = new Clock();
	const shown = $derived(clock(time.now));
	const place = $derived(restingPlace(time.now));

	let button = $state<HTMLButtonElement>();
	$effect(() => button?.focus({ preventScroll: true }));
</script>

<button
	bind:this={button}
	type="button"
	aria-label={t('Réveiller l’écran')}
	style:--x={place.x}
	style:--y={place.y}
	onclick={onwake}
>
	<span class="block">
		<span class="time">{shown.time}</span>
		<span class="date">{shown.date}</span>
		<span>
			{connection.status === 'open'
				? summary(litRooms(connection.live))
				: t('Connexion au serveur perdue')}
		</span>
	</span>
</button>

<style>
	button {
		z-index: 20;
		position: fixed;
		inset: 0;
		width: 100%;
		padding: var(--space-6);
		border: 0;
		background: var(--rest);
		color: var(--on-rest);
		text-align: start;
		cursor: none;
		animation: appear var(--lighting) var(--ease);
	}

	/* Un écran noir est un seul grand bouton : son contour n'aide personne. */
	button:focus-visible {
		outline: none;
	}

	.block {
		position: absolute;
		top: calc(var(--space-6) + var(--y) * (100% - 2 * var(--space-6)));
		left: calc(var(--space-6) + var(--x) * (100% - 2 * var(--space-6)));
		display: grid;
		gap: var(--space-2);
		width: max-content;
		max-width: calc(100% - 2 * var(--space-6));
		font-size: var(--text-l);
		translate: calc(var(--x) * -100%) calc(var(--y) * -100%);
	}

	.time {
		font-size: var(--text-clock);
		font-variant-numeric: tabular-nums;
		letter-spacing: -0.03em;
		line-height: 1;
	}

	.date {
		font-size: var(--text-heading);
	}

	@keyframes appear {
		from {
			opacity: 0;
		}
	}
</style>
