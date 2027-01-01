<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import type { Lamp } from '#lib/lighting.ts';
	import type { LiveHome } from '#lib/live.ts';
	import type { Device, Room } from '#lib/model.ts';
	import { clipOf } from '#lib/outline.ts';
	import { controlIcon, isActive } from '#lib/room.ts';
	import { Button } from '@ui-sdk/svelte/button';
	import Glow from './Glow.svelte';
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

	const clip = $derived(room.outline && clipOf(room.outline, room.area));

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

<!-- Un agent IA choisit l'appareil dans la liste : le plan répète les mêmes gestes. -->
<div
	class={['plan', { shaped: clip }]}
	role="group"
	aria-label={t('Plan de la pièce')}
	data-agent-hidden
	style:--ratio={room.area.width / room.area.length}
>
	{#if clip}<div class="walls" style:clip-path={clip}></div>{/if}
	<Glow area={room.area} {lamps} {clip} />
	{#each controls as { id, name, icon, active, busy, left, top } (id)}
		<Button
			class={['spot', { active }]}
			aria-label={t('Régler, {name}', { name })}
			aria-busy={busy}
			aria-pressed={selected === id}
			style="--left: {left}; --top: {top}"
			onclick={() => (selected = id)}
		>
			<Icon name={icon} />
		</Button>
	{/each}
</div>

<style>
	.plan {
		--edge-space: calc(var(--touch) / 2 + var(--space-2));
		position: relative;
		width: min(100%, 60dvh * var(--ratio));
		aspect-ratio: var(--ratio);
		margin-inline: auto;
		border: var(--gap) solid var(--paper);
		border-radius: var(--radius-large);
		box-shadow: var(--raised);
	}

	/* Une pièce de forme libre : ses murs suivent son contour, à l'intérieur de sa place. */
	.shaped {
		border: 0;
		border-radius: 0;
		box-shadow: none;
	}

	.walls {
		--inset: 0px;
		--rounding: var(--radius-large);
		position: absolute;
		inset: 0;
		background: var(--paper);
	}

	.shaped :global(.room-light) {
		--inset: var(--gap);
		--rounding: calc(var(--radius-large) - var(--gap));
	}

	.plan:not(.shaped) :global(.room-light) {
		border-radius: calc(var(--radius-large) - var(--gap));
	}

	.plan :global(.spot) {
		position: absolute;
		/* Un appareil posé contre un mur garde son bouton entier dans la pièce. */
		top: clamp(var(--edge-space), var(--top), 100% - var(--edge-space));
		left: clamp(var(--edge-space), var(--left), 100% - var(--edge-space));
		display: grid;
		width: var(--touch);
		height: var(--touch);
		padding: 0;
		border: 0;
		border-radius: var(--round);
		background: var(--lamp-off);
		color: var(--on-floor);
		place-items: center;
		translate: -50% -50%;
		transition:
			background var(--fast) var(--ease),
			scale var(--fast) var(--ease);
	}

	.plan :global(.spot.active) {
		background: var(--lamp-on);
		color: var(--on-light);
		box-shadow: 0 2px 10px color-mix(in srgb, var(--on-light) 22%, transparent);
	}

	.plan :global(.spot[aria-pressed='true']) {
		z-index: 1;
		outline: var(--line) solid var(--ink);
		outline-offset: 3px;
		scale: 1.12;
	}

	.plan :global(.spot[aria-busy='true']) {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}
</style>
