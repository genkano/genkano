<script lang="ts">
	import { lightShare, roomLight, type Lamp } from '#lib/lighting.ts';
	import type { Floor, Room } from '#lib/model.ts';
	import LampIcon from './LampIcon.svelte';

	interface Props {
		floor: Floor;
		lamps: Lamp[];
		/** Les commandes peuvent partir. */
		ready: boolean;
		/** Appelé quand on touche la lampe d'une pièce. */
		ontoggle: (room: Room, on: boolean) => void;
	}

	let { floor, lamps, ready, ontoggle }: Props = $props();

	const uid = $props.id();

	const rooms = $derived(
		floor.rooms.map((room) => {
			const own = lamps.filter((lamp) => lamp.room === room.id);
			const light = roomLight(own);
			return {
				room,
				...room.area,
				lamps: own,
				light,
				share: lightShare(light),
				available: own.some((lamp) => lamp.available),
				busy: own.some((lamp) => lamp.busy)
			};
		})
	);

	const percent = (part: number, whole: number) => `${(part / whole) * 100}%`;

	/** Portée du halo d'une lampe, selon sa luminosité et la taille de la pièce. */
	const reach = ({ area }: Room, lamp: Lamp) =>
		lamp.on ? Math.max(area.width, area.length) * (0.25 + lamp.brightness / 250) : 0;
</script>

<section aria-label={floor.name} style:aspect-ratio="{floor.width} / {floor.length}">
	<svg viewBox="0 0 {floor.width} {floor.length}" aria-hidden="true">
		{#each rooms as { room, x, y, width, length, lamps, share } (room.id)}
			<clipPath id="{uid}-{room.id}"><rect {x} {y} {width} height={length} /></clipPath>
			<rect class="floor" {x} {y} {width} height={length} style:--share="{share}%" />
			<g clip-path="url(#{uid}-{room.id})">
				{#each lamps as lamp (lamp.id)}
					<circle cx={lamp.position.x} cy={lamp.position.y} style:r="{reach(room, lamp)}px" />
				{/each}
			</g>
		{/each}
		{#each rooms as { room, x, y, width, length } (room.id)}
			<rect class="wall" {x} {y} {width} height={length} />
		{/each}
	</svg>

	{#each rooms as { room, x, y, width, length, light, lamps, available, busy } (room.id)}
		<div
			class={['room', { lit: light > 0 }]}
			style:left={percent(x, floor.width)}
			style:top={percent(y, floor.length)}
			style:width={percent(width, floor.width)}
			style:height={percent(length, floor.length)}
		>
			<h2><a href="/piece/?id={encodeURIComponent(room.id)}">{room.name}</a></h2>
			{#if lamps.length > 0}
				<p>{!available ? 'Injoignable' : light > 0 ? `${light} %` : 'Éteint'}</p>
				<button
					type="button"
					aria-pressed={light > 0}
					aria-busy={busy}
					disabled={!ready || !available}
					aria-label="Lumière, {room.name}"
					onclick={() => ontoggle(room, light === 0)}
				>
					<LampIcon />
				</button>
			{/if}
		</div>
	{/each}
</section>

<style>
	section {
		position: relative;
		width: 100%;
		border: var(--line) solid var(--wall);
		box-shadow: var(--space-2) var(--space-3) 0 var(--shadow);
	}

	svg {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
	}

	.floor {
		fill: color-mix(in srgb, var(--light) var(--share), var(--floor));
		transition: fill var(--lighting) var(--ease);
	}

	circle {
		fill: var(--glow);
		opacity: 0.6;
		transition: r var(--lighting) var(--ease);
	}

	.wall {
		fill: none;
		stroke: var(--wall);
		stroke-width: calc(var(--line) * 2);
		vector-effect: non-scaling-stroke;
	}

	.room {
		position: absolute;
		display: flex;
		flex-direction: column;
		justify-content: flex-end;
		padding: var(--space-2);
		color: var(--on-floor);
		transition: color var(--fast) var(--ease);
	}

	.lit {
		color: var(--on-light);
	}

	h2 {
		font-size: var(--text-s);
		font-weight: var(--bold);
		line-height: 1.2;
	}

	a {
		text-decoration: none;
	}

	/* Toute la pièce mène à ses appareils, sauf le bouton de lumière. */
	a::after {
		position: absolute;
		inset: 0;
		content: '';
	}

	a:focus-visible {
		outline: none;
	}

	a:focus-visible::after {
		outline: var(--line) solid currentColor;
		outline-offset: calc(var(--line) * -3);
	}

	p {
		font-size: var(--text-s);
		line-height: 1.2;
	}

	button {
		z-index: 1;
		position: absolute;
		top: var(--space-1);
		right: var(--space-1);
		display: grid;
		width: var(--touch);
		height: var(--touch);
		padding: 0;
		border: var(--line) solid var(--wall);
		border-radius: var(--round);
		place-items: center;
		background: var(--lamp-off);
		color: inherit;
		transition:
			background var(--fast) var(--ease),
			scale var(--fast) var(--ease);
	}

	.lit button {
		background: var(--lamp-on);
	}

	button[aria-busy='true'] {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	button:disabled {
		opacity: 0.55;
		cursor: default;
	}

	button:active {
		scale: 0.92;
	}

	button:focus-visible {
		outline-color: currentColor;
	}
</style>
