<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { roomLight, type Lamp } from '#lib/lighting.ts';
	import type { Floor, Room } from '#lib/model.ts';
	import { clipOf, innerArea } from '#lib/outline.ts';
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
		/** Une mesure à lire dans la pièce, comme sa température. */
		note?: (room: Room) => string | undefined;
	}

	let { floor, lamps, ready, ontoggle, note }: Props = $props();

	/** Les pièces qui ne sont pas des rectangles. Leur dessin ne suit que le plan, pas les lampes. */
	const shapes = $derived(
		new Map(
			floor.rooms.flatMap(({ id, area, outline }) => {
				if (!outline) return [];
				const inner = innerArea(outline);
				const side = (before: number, own: number) => `${(before / own) * 100}%`;
				const left = inner.x - area.x;
				const top = inner.y - area.y;
				const right = area.width - left - inner.width;
				const bottom = area.length - top - inner.length;
				return [
					[
						id,
						{
							clip: clipOf(outline, area),
							// Le nom et la lampe se lisent dans le plus grand rectangle de la pièce.
							left: percent(left, area.width),
							top: percent(top, area.length),
							width: percent(inner.width, area.width),
							height: percent(inner.length, area.length),
							// De ce rectangle jusqu'aux bords de la pièce, pour que toute la pièce se touche.
							reach: [
								side(-top, inner.length),
								side(-right, inner.width),
								side(-bottom, inner.length),
								side(-left, inner.width)
							].join(' '),
							ring: outline.map(({ x, y }) => `${x - area.x},${y - area.y}`).join(' ')
						}
					] as const
				];
			})
		)
	);

	const rooms = $derived(
		floor.rooms.map((room) => {
			const own = lamps.filter((lamp) => lamp.room === room.id);
			return {
				room,
				...room.area,
				shape: shapes.get(room.id),
				note: note?.(room),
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
		{#each rooms as { room, x, y, width, length, shape, light, lamps, available, busy, note } (room.id)}
			<div
				class={['place', { shaped: shape }]}
				style:left={percent(x, floor.width)}
				style:top={percent(y, floor.length)}
				style:width={percent(width, floor.width)}
				style:height={percent(length, floor.length)}
			>
				<div class={['room', { lit: light > 0 }]} style:clip-path={shape?.clip}>
					<Glow area={room.area} {lamps} />
					{#if shape}
						<svg
							class="ring"
							viewBox="0 0 {width} {length}"
							preserveAspectRatio="none"
							aria-hidden="true"
						>
							<polygon points={shape.ring} />
						</svg>
					{/if}
					<div
						class="inner"
						style:left={shape?.left}
						style:top={shape?.top}
						style:width={shape?.width}
						style:height={shape?.height}
						style:--reach={shape?.reach}
					>
						<h2>
							<Link
								href="/piece/?id={encodeURIComponent(room.id)}"
								aria-label={t('Ouvrir {name}', { name: room.name })}
							>
								{room.name}
							</Link>
						</h2>
						<div class="values">
							{#if note}<p class="note">{note}</p>{/if}
							{#if lamps.length > 0}
								<p>
									{!available
										? t('Injoignable')
										: light > 0
											? t('{value} %', { value: light })
											: t('Éteint')}
								</p>
							{/if}
						</div>
						{#if lamps.length > 0}
							<div class="lamp">
								<LightButton
									label={t('Lumière, {name}', { name: room.name })}
									on={light > 0}
									{busy}
									disabled={!ready || !available}
									onchange={(on) => ontoggle(room, on)}
								/>
							</div>
						{/if}
					</div>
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
		pointer-events: none;
	}

	.room {
		position: relative;
		height: 100%;
		border-radius: calc(var(--radius-large) - var(--gap));
		color: var(--on-floor);
		transition: color var(--fast) var(--ease);
		pointer-events: auto;
	}

	/* La découpe recule elle-même chaque mur, et laisse toucher la pièce posée dans un creux. */
	.place.shaped {
		padding: 0;
	}

	.shaped .room {
		--inset: calc(var(--gap) / 2);
		--rounding: calc(var(--radius-large) - var(--gap));
		border-radius: 0;
	}

	.inner {
		position: absolute;
		inset: 0;
		display: flex;
		flex-direction: column;
		justify-content: flex-end;
		container: room / size;
		padding: var(--space-2) var(--space-3);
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
		inset: var(--reach, 0);
		border-radius: calc(var(--radius-large) - var(--gap));
		content: '';
	}

	.ring {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		visibility: hidden;
		pointer-events: none;
	}

	.ring polygon {
		fill: none;
		stroke: currentColor;
		/* La moitié du trait et le mur sont découpés. */
		stroke-width: calc(var(--line) * 4 + var(--gap));
		vector-effect: non-scaling-stroke;
	}

	.shaped:has(h2 :global(a:focus-visible)) .ring {
		visibility: visible;
	}

	.shaped h2 :global(a:focus-visible::after) {
		outline: none;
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

	/* Sur une ligne si la pièce est assez large. */
	.values {
		display: flex;
		flex-wrap: wrap;
		column-gap: var(--space-3);
		pointer-events: none;
	}

	/* Une petite pièce garde son nom et sa lumière. */
	@container room (width < 5.5rem) or (height < 4.5rem) or ((width < 7.5rem) and (height < 6.5rem)) {
		.note {
			display: none;
		}
	}

	.lamp {
		z-index: 2;
		position: absolute;
		top: var(--space-1);
		right: var(--space-1);
	}
</style>
