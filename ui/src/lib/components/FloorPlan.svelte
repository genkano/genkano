<script lang="ts">
	import { roomLight, type Lamp } from '#lib/lighting.ts';
	import type { Floor, Room } from '#lib/model.ts';
	import Glow from './Glow.svelte';
	import LightButton from './LightButton.svelte';
	import Link from './Link.svelte';

	interface Props {
		floor: Floor;
		lamps: Lamp[];
		/** Les commandes peuvent partir. */
		ready: boolean;
		/** Appelé quand on touche la lampe d'une pièce. */
		ontoggle: (room: Room, on: boolean) => void;
	}

	let { floor, lamps, ready, ontoggle }: Props = $props();

	const rooms = $derived(
		floor.rooms.map((room) => {
			const own = lamps.filter((lamp) => lamp.room === room.id);
			return {
				room,
				...room.area,
				lamps: own,
				light: roomLight(own),
				available: own.some((lamp) => lamp.available),
				busy: own.some((lamp) => lamp.busy)
			};
		})
	);

	const percent = (part: number, whole: number) => `${(part / whole) * 100}%`;
</script>

<div class="slab">
	<section aria-label={floor.name} style:aspect-ratio="{floor.width} / {floor.length}">
		{#each rooms as { room, x, y, width, length, light, lamps, available, busy } (room.id)}
			<div
				class="place"
				style:left={percent(x, floor.width)}
				style:top={percent(y, floor.length)}
				style:width={percent(width, floor.width)}
				style:height={percent(length, floor.length)}
			>
				<div class={['room', { lit: light > 0 }]}>
					<Glow area={room.area} {lamps} />
					<h2>
						<Link href="/piece/?id={encodeURIComponent(room.id)}" aria-label="Ouvrir {room.name}">
							{room.name}
						</Link>
					</h2>
					{#if lamps.length > 0}
						<p>{!available ? 'Injoignable' : light > 0 ? `${light} %` : 'Éteint'}</p>
						<div class="lamp">
							<LightButton
								label="Lumière, {room.name}"
								on={light > 0}
								{busy}
								disabled={!ready || !available}
								onchange={(on) => ontoggle(room, on)}
							/>
						</div>
					{/if}
				</div>
			</div>
		{/each}
	</section>
</div>

<style>
	/* La dalle : les murs sont l'espace qu'elle laisse voir entre les pièces. */
	.slab {
		padding: var(--gap);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	section {
		position: relative;
	}

	.place {
		position: absolute;
		padding: calc(var(--gap) / 2);
	}

	.room {
		position: relative;
		display: flex;
		flex-direction: column;
		justify-content: flex-end;
		height: 100%;
		padding: var(--space-2) var(--space-3);
		border-radius: calc(var(--radius-large) - var(--gap));
		color: var(--on-floor);
		transition: color var(--fast) var(--ease);
	}

	.lit {
		color: var(--on-light);
	}

	h2 {
		z-index: 1;
		font-size: var(--text-s);
		font-weight: var(--strong);
		line-height: 1.2;
	}

	h2 :global(a) {
		text-decoration: none;
	}

	/* Toute la pièce mène à ses appareils, sauf le bouton de lumière. */
	h2 :global(a::after) {
		position: absolute;
		inset: 0;
		border-radius: calc(var(--radius-large) - var(--gap));
		content: '';
	}

	h2 :global(a:focus-visible) {
		outline: none;
	}

	h2 :global(a:focus-visible::after) {
		outline: var(--line) solid currentColor;
		outline-offset: calc(var(--line) * -2);
	}

	p {
		position: relative;
		font-size: var(--text-s);
		font-variant-numeric: tabular-nums;
		line-height: 1.2;
		pointer-events: none;
	}

	.lamp {
		z-index: 2;
		position: absolute;
		top: var(--space-1);
		right: var(--space-1);
	}
</style>
