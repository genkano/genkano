<script lang="ts">
	import type { Device, Floor, Plan, Position, Room } from '#lib/model.ts';
	import { t } from '#lib/i18n/index.ts';
	import { RULERS, written } from '#lib/length.ts';
	import { measure } from '#lib/lengths.svelte.ts';
	import { clipOf, cornersOf, innerArea, wallLength, wallMiddle } from '#lib/outline.ts';
	import {
		drag,
		grip,
		moveRoom,
		placementAt,
		removeCorner,
		type Grip,
		type Part
	} from '#lib/plan.ts';

	interface Props {
		plan: Plan;
		floor: Floor;
		devices: Device[];
		/** Ce que l'on dessine : les pièces, ou la place des appareils. */
		mode: 'rooms' | 'devices';
		/** La pièce ou l'appareil choisi. */
		selected: string | undefined;
		/** Le coin ou le mur choisi dans cette pièce. */
		part: Part | undefined;
	}

	let { plan, floor, devices, mode, selected = $bindable(), part = $bindable() }: Props = $props();

	let canvas: HTMLElement;
	let canvasWidth = $state(0);
	/** Le geste en cours : l'écart entre le doigt et ce qu'il tient. */
	let grab: Position | undefined;
	/** Le coin ou le mur tenu, et la pièce au début du geste. */
	let held: Grip | undefined;

	const ruler = $derived(RULERS[measure.lengths]);

	const placed = $derived(
		devices.flatMap(({ id, name }) => {
			const placement = plan.placements[id];
			const here = floor.rooms.some((room) => room.id === placement?.room);
			return here ? { id, name, position: placement.position } : [];
		})
	);

	const shapes = $derived(
		floor.rooms.map((room) => {
			const inner = room.outline && innerArea(room.outline);
			return {
				room,
				clip: room.outline && clipOf(room.outline, room.area),
				left: inner && percent(inner.x - room.area.x, room.area.width),
				top: inner && percent(inner.y - room.area.y, room.area.length)
			};
		})
	);

	/** Une poignée large comme un doigt, sauf si elle cacherait toute une petite pièce. */
	const TOUCH = 44;

	/** Les poignées de la pièce choisie. */
	const handles = $derived.by(() => {
		const room = mode === 'rooms' && floor.rooms.find(({ id }) => id === selected);
		if (!room) return undefined;
		const corners = cornersOf(room);
		const scale = canvasWidth / floor.width;
		const shortest = Math.min(room.area.width, room.area.length) * scale;
		const size = Math.max(Math.min(TOUCH, shortest / 3), TOUCH / 2);
		return {
			room,
			corners,
			size,
			walls: corners.flatMap((_, index) => {
				const length = wallLength(corners, index);
				// Un mur trop court à l'écran laisse la place à ses coins. Le panneau le règle aussi.
				if (length * scale < size * 2) return [];
				const text = written(length, measure.lengths);
				return [{ index, text, middle: wallMiddle(corners, index) }];
			})
		};
	});

	const isPart = (kind: Part['kind'], index: number) => part?.kind === kind && part.index === index;

	const isChosen = (room: Room) => mode === 'rooms' && selected === room.id;

	const percent = (part: number, whole: number) => `${(part / whole) * 100}%`;

	/** Le point du plan sous le doigt, en centimètres. */
	function pointAt(event: PointerEvent): Position {
		const box = canvas.getBoundingClientRect();
		return {
			x: ((event.clientX - box.left) / box.width) * floor.width,
			y: ((event.clientY - box.top) / box.height) * floor.length
		};
	}

	function choose(id: string, next?: Part) {
		selected = id;
		part = next;
	}

	function start(event: PointerEvent, id: string, origin: Position) {
		if (event.button !== 0) return;
		event.stopPropagation();
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
		choose(id);
		const point = pointAt(event);
		grab = { x: point.x - origin.x, y: point.y - origin.y };
	}

	function target(event: PointerEvent): Position | undefined {
		if (!grab) return undefined;
		const point = pointAt(event);
		return { x: point.x - grab.x, y: point.y - grab.y };
	}

	function dragRoom(event: PointerEvent, room: Room) {
		const to = target(event);
		if (to) moveRoom(plan, floor, room, to, measure.lengths);
	}

	function startPart(event: PointerEvent, room: Room, next: Part) {
		if (event.button !== 0) return;
		const begun = grip(room, next);
		start(event, room.id, begun.at);
		part = next;
		held = begun;
	}

	function dragPart(event: PointerEvent, room: Room) {
		const to = target(event);
		if (to && held) part = drag(plan, floor, room, held, to, measure.lengths);
	}

	function drop() {
		grab = undefined;
		held = undefined;
	}

	function pressPart(event: KeyboardEvent, room: Room, own: Part) {
		if (own.kind === 'corner' && (event.key === 'Delete' || event.key === 'Backspace')) {
			event.preventDefault();
			if (removeCorner(plan, floor, room, own.index)) part = undefined;
			return;
		}
		const begun = grip(room, own);
		nudge(event, begun.at, (to) => {
			part = drag(plan, floor, room, begun, to, measure.lengths);
		});
	}

	function dragDevice(event: PointerEvent, id: string) {
		const to = target(event);
		const placement = to && placementAt(floor, to);
		if (placement) plan.placements[id] = placement;
	}

	function placeHere(event: PointerEvent) {
		if (event.button !== 0) return;
		if (mode === 'rooms') {
			selected = undefined;
			part = undefined;
			return;
		}
		const placement = placementAt(floor, pointAt(event));
		if (selected && placement) plan.placements[selected] = placement;
	}

	const ARROWS: Record<string, Position> = {
		ArrowLeft: { x: -1, y: 0 },
		ArrowRight: { x: 1, y: 0 },
		ArrowUp: { x: 0, y: -1 },
		ArrowDown: { x: 0, y: 1 }
	};

	function nudge(event: KeyboardEvent, from: Position, move: (to: Position) => void) {
		const arrow = ARROWS[event.key];
		if (!arrow) return;
		event.preventDefault();
		move({ x: from.x + arrow.x * ruler.grid, y: from.y + arrow.y * ruler.grid });
	}
</script>

<!-- Au clavier, le panneau de réglage place un appareil sans viser un point. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	class="canvas"
	bind:this={canvas}
	style:aspect-ratio="{floor.width} / {floor.length}"
	style:--columns={floor.width / ruler.dots}
	style:--rows={floor.length / ruler.dots}
	bind:clientWidth={canvasWidth}
	onpointerdown={placeHere}
>
	{#each shapes as { room, clip, left, top } (room.id)}
		<div
			class={['room', { chosen: isChosen(room), shaped: clip }]}
			style:left={percent(room.area.x, floor.width)}
			style:top={percent(room.area.y, floor.length)}
			style:width={percent(room.area.width, floor.width)}
			style:height={percent(room.area.length, floor.length)}
			style:clip-path={clip}
		>
			{#snippet name()}<span class="name" style:left style:top>{room.name}</span>{/snippet}
			{#if mode === 'rooms'}
				<button
					type="button"
					class="body"
					aria-pressed={isChosen(room)}
					onpointerdown={(event) => start(event, room.id, room.area)}
					onpointermove={(event) => dragRoom(event, room)}
					onpointerup={drop}
					onpointercancel={drop}
					onclick={() => choose(room.id)}
					onkeydown={(event) =>
						nudge(event, room.area, (to) => moveRoom(plan, floor, room, to, measure.lengths))}
				>
					{@render name()}
				</button>
			{:else}
				<span class="body">{@render name()}</span>
			{/if}
		</div>
	{/each}

	{#if handles}
		{const { room, corners, walls, size } = $derived(handles)}
		{#snippet handle(own: Part, at: Position, label: string, text?: string)}
			<button
				type="button"
				class={['handle', own.kind]}
				aria-label={label}
				aria-pressed={isPart(own.kind, own.index)}
				style:left={percent(at.x, floor.width)}
				style:top={percent(at.y, floor.length)}
				style:--size="{size}px"
				onpointerdown={(event) => startPart(event, room, own)}
				onpointermove={(event) => dragPart(event, room)}
				onpointerup={drop}
				onpointercancel={drop}
				onclick={() => choose(room.id, part ?? own)}
				onkeydown={(event) => pressPart(event, room, own)}
			>
				{#if text}<span>{text}</span>{/if}
			</button>
		{/snippet}
		{#each walls as { index, text, middle } (index)}
			{@render handle(
				{ kind: 'wall', index },
				middle,
				t('Mur {number}, {length}', { number: index + 1, length: text }),
				text
			)}
		{/each}
		{#each corners as corner, index (index)}
			{@render handle({ kind: 'corner', index }, corner, t('Coin {number}', { number: index + 1 }))}
		{/each}
	{/if}

	{#if mode === 'devices'}
		{#each placed as { id, name, position } (id)}
			<button
				type="button"
				class="device"
				aria-label={name}
				aria-pressed={selected === id}
				style:left={percent(position.x, floor.width)}
				style:top={percent(position.y, floor.length)}
				onpointerdown={(event) => start(event, id, position)}
				onpointermove={(event) => dragDevice(event, id)}
				onpointerup={drop}
				onpointercancel={drop}
				onclick={() => choose(id)}
				onkeydown={(event) =>
					nudge(event, position, (to) => {
						const placement = placementAt(floor, to);
						if (placement) plan.placements[id] = placement;
					})}
			></button>
		{/each}
	{/if}
</div>

<style>
	.canvas {
		position: relative;
		border-radius: var(--radius);
		box-shadow: var(--raised);
		/* Un point tous les mètres. */
		background: radial-gradient(circle, var(--lamp-off) 1.5px, transparent 2px) 0 0 /
			calc(100% / var(--columns)) calc(100% / var(--rows)) var(--paper);
		touch-action: none;
		user-select: none;
	}

	.room {
		position: absolute;
		border: calc(var(--gap) / 2) solid var(--paper);
		border-radius: var(--radius);
		background: var(--floor) padding-box;
		color: var(--on-floor);
	}

	.chosen {
		z-index: 1;
		background: var(--light) padding-box;
		color: var(--on-light);
	}

	/* La découpe recule elle-même chaque mur, et laisse toucher la pièce posée dans un creux. */
	.shaped {
		--inset: calc(var(--gap) / 2);
		--rounding: var(--radius);
		border: 0;
		border-radius: 0;
	}

	.body {
		display: block;
		position: relative;
		overflow: hidden;
		width: 100%;
		height: 100%;
		padding: 0;
		border: 0;
		background: transparent;
		color: inherit;
		font-size: var(--text-s);
		font-weight: var(--strong);
		line-height: 1.2;
		text-align: start;
	}

	.name {
		position: absolute;
		top: 0;
		left: 0;
		padding: var(--space-1) var(--space-2);
	}

	.shaped .name {
		margin: calc(var(--gap) / 2);
	}

	/* Sous le mur du haut, les mesures d'une pièce choisie ne cachent pas son nom. */
	.chosen .name {
		padding-top: var(--space-4);
		padding-left: var(--space-4);
	}

	button.body {
		cursor: grab;
	}

	.body:focus-visible {
		outline-color: currentColor;
		outline-offset: calc(var(--line) * -2);
	}

	.shaped .body:focus-visible .name {
		text-decoration: underline;
	}

	.handle {
		z-index: 2;
		position: absolute;
		display: grid;
		min-width: var(--size);
		height: var(--size);
		padding: 0;
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		cursor: move;
		place-items: center;
		translate: -50% -50%;
	}

	/* Un coin passe devant les murs qu'il relie. */
	.corner {
		z-index: 3;
		width: var(--size);
		border-radius: var(--round);
	}

	.wall span {
		padding: 0 var(--space-2);
		border: var(--hairline) solid var(--panel);
		border-radius: var(--radius);
		background: var(--paper);
		color: var(--ink);
		font-size: var(--text-xs);
		font-variant-numeric: tabular-nums;
		font-weight: var(--strong);
		white-space: nowrap;
	}

	.wall[aria-pressed='true'] span {
		background: var(--panel);
		color: var(--on-panel);
	}

	.corner::after,
	.device::after {
		width: 1.25rem;
		height: 1.25rem;
		border: var(--line) solid var(--panel);
		border-radius: var(--round);
		background: var(--lamp-on);
		content: '';
	}

	.corner::after {
		width: var(--space-4);
		height: var(--space-4);
	}

	.corner[aria-pressed='true']::after {
		background: var(--panel);
		scale: 1.25;
	}

	.device {
		position: absolute;
		display: grid;
		width: var(--touch);
		height: var(--touch);
		padding: 0;
		border: 0;
		border-radius: var(--round);
		background: transparent;
		cursor: grab;
		place-items: center;
		translate: -50% -50%;
	}

	.device[aria-pressed='true'] {
		z-index: 1;
	}

	.device[aria-pressed='true']::after {
		background: var(--light);
		scale: 1.4;
	}
</style>
