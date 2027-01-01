<script lang="ts">
	import { glowRadius, lightShare, roomLight, type Lamp } from '#lib/lighting.ts';
	import type { Rect } from '#lib/model.ts';

	interface Props {
		area: Rect;
		lamps: Lamp[];
		/** La découpe d'une pièce qui n'est pas un rectangle. */
		clip?: string;
	}

	/** La lumière d'une pièce : son sol, et un halo autour de chaque lampe allumée. */
	let { area, lamps, clip }: Props = $props();

	const percent = (part: number, whole: number) => `${(part / whole) * 100}%`;
</script>

<div
	class="room-light"
	aria-hidden="true"
	style:--share="{lightShare(roomLight(lamps))}%"
	style:clip-path={clip}
>
	{#each lamps as lamp (lamp.id)}
		<i
			style:left={percent(lamp.position.x - area.x, area.width)}
			style:top={percent(lamp.position.y - area.y, area.length)}
			style:width={percent(2 * glowRadius(area, { ...lamp, on: true }), area.width)}
			style:scale={lamp.on ? 1 : 0}
			style:opacity={lamp.on ? 1 : 0}
		></i>
	{/each}
</div>

<style>
	div {
		position: absolute;
		inset: 0;
		overflow: hidden;
		border-radius: inherit;
		background: color-mix(in srgb, var(--light) var(--share), var(--floor));
		transition: background var(--lighting) var(--ease);
	}

	i {
		position: absolute;
		aspect-ratio: 1;
		border-radius: var(--round);
		background: radial-gradient(
			closest-side,
			var(--glow),
			color-mix(in srgb, var(--glow) 70%, transparent) 45%,
			transparent
		);
		translate: -50% -50%;
		transition:
			scale var(--lighting) var(--ease),
			width var(--lighting) var(--ease),
			opacity var(--lighting) var(--ease);
	}
</style>
