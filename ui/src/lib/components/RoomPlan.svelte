<script lang="ts">
	import { glowRadius, lightShare, roomLight, type Lamp } from '#lib/lighting.ts';
	import type { LiveHome } from '#lib/live.ts';
	import type { Device, Room } from '#lib/model.ts';
	import { controlIcon, isActive } from '#lib/room.ts';
	import Icon from './Icon.svelte';

	interface Props {
		room: Room;
		devices: Device[];
		lamps: Lamp[];
		live: LiveHome;
		/** L'appareil choisi. */
		selected: string | undefined;
	}

	let { room, devices, lamps, live, selected = $bindable() }: Props = $props();

	const share = $derived(lightShare(roomLight(lamps)));
	const controls = $derived(
		devices.flatMap((device) => {
			const icon = controlIcon(device);
			if (!icon || !device.placement) return [];
			const { x, y } = device.placement.position;
			return {
				id: device.id,
				name: device.name,
				icon,
				active: isActive(live, device),
				busy: Object.values(live.pending).includes(device.id),
				left: `${((x - room.area.x) / room.area.width) * 100}%`,
				top: `${((y - room.area.y) / room.area.length) * 100}%`
			};
		})
	);
</script>

<div
	class="plan"
	role="group"
	aria-label="Plan de la pièce"
	style:--ratio={room.area.width / room.area.length}
>
	<svg
		viewBox="{room.area.x} {room.area.y} {room.area.width} {room.area.length}"
		preserveAspectRatio="none"
		aria-hidden="true"
	>
		<rect
			x={room.area.x}
			y={room.area.y}
			width={room.area.width}
			height={room.area.length}
			style:--share="{share}%"
		/>
		{#each lamps as lamp (lamp.id)}
			<circle cx={lamp.position.x} cy={lamp.position.y} style:r="{glowRadius(room.area, lamp)}px" />
		{/each}
	</svg>
	{#each controls as { id, name, icon, active, busy, left, top } (id)}
		<button
			type="button"
			class={{ active }}
			aria-label="Régler, {name}"
			aria-pressed={selected === id}
			aria-busy={busy}
			style:--left={left}
			style:--top={top}
			onclick={() => (selected = id)}
		>
			<Icon name={icon} />
		</button>
	{/each}
</div>

<style>
	.plan {
		--edge: calc(var(--touch) / 2 + var(--space-1));
		position: relative;
		width: min(100%, 60dvh * var(--ratio));
		aspect-ratio: var(--ratio);
		margin-inline: auto;
		border: calc(var(--line) * 2) solid var(--wall);
		box-shadow: var(--space-2) var(--space-3) 0 var(--shadow);
	}

	svg {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		overflow: hidden;
	}

	rect {
		fill: color-mix(in srgb, var(--light) var(--share), var(--floor));
		transition: fill var(--lighting) var(--ease);
	}

	circle {
		fill: var(--glow);
		opacity: 0.6;
		transition: r var(--lighting) var(--ease);
	}

	button {
		position: absolute;
		/* Un appareil posé contre un mur garde son bouton entier dans la pièce. */
		top: clamp(var(--edge), var(--top), 100% - var(--edge));
		left: clamp(var(--edge), var(--left), 100% - var(--edge));
		display: grid;
		width: var(--touch);
		height: var(--touch);
		padding: 0;
		border: var(--line) solid var(--wall);
		border-radius: var(--round);
		background: var(--lamp-off);
		color: var(--on-floor);
		place-items: center;
		translate: -50% -50%;
		transition:
			background var(--fast) var(--ease),
			scale var(--fast) var(--ease);
	}

	.active {
		background: var(--lamp-on);
		color: var(--on-light);
	}

	button[aria-pressed='true'] {
		z-index: 1;
		outline: var(--line) solid var(--lamp-on);
		scale: 1.2;
	}

	button[aria-busy='true'] {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	button:focus-visible {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}
</style>
