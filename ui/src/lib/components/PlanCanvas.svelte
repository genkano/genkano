<script lang="ts">
	import type { Device, Floor, Plan, Position, Room } from '#lib/model.ts';
	import { moveRoom, placementAt, resizeRoom, STEP } from '#lib/plan.ts';

	interface Props {
		plan: Plan;
		floor: Floor;
		devices: Device[];
		/** Ce que l'on dessine : les pièces, ou la place des appareils. */
		mode: 'rooms' | 'devices';
		/** La pièce ou l'appareil choisi. */
		selected: string | undefined;
	}

	let { plan, floor, devices, mode, selected = $bindable() }: Props = $props();

	let canvas: HTMLElement;
	/** Le geste en cours : l'écart entre le doigt et ce qu'il tient. */
	let grab: Position | undefined;

	const placed = $derived(
		devices.flatMap(({ id, name }) => {
			const placement = plan.placements[id];
			const here = floor.rooms.some((room) => room.id === placement?.room);
			return here ? { id, name, position: placement.position } : [];
		})
	);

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

	function start(event: PointerEvent, id: string, origin: Position) {
		if (event.button !== 0) return;
		event.stopPropagation();
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
		selected = id;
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
		if (to) moveRoom(plan, floor, room, to);
	}

	function dragCorner(event: PointerEvent, room: Room) {
		const to = target(event);
		if (to) resizeRoom(plan, floor, room, { width: to.x, length: to.y });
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
			return;
		}
		const placement = placementAt(floor, pointAt(event));
		if (selected && placement) plan.placements[selected] = placement;
	}

	const ARROWS: Record<string, Position> = {
		ArrowLeft: { x: -STEP, y: 0 },
		ArrowRight: { x: STEP, y: 0 },
		ArrowUp: { x: 0, y: -STEP },
		ArrowDown: { x: 0, y: STEP }
	};

	function nudge(event: KeyboardEvent, from: Position, move: (to: Position) => void) {
		const arrow = ARROWS[event.key];
		if (!arrow) return;
		event.preventDefault();
		move({ x: from.x + arrow.x, y: from.y + arrow.y });
	}
</script>

<!-- Au clavier, le panneau de réglage place un appareil sans viser un point. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	class="canvas"
	bind:this={canvas}
	style:aspect-ratio="{floor.width} / {floor.length}"
	style:--columns={floor.width / 100}
	style:--rows={floor.length / 100}
	onpointerdown={placeHere}
>
	{#each floor.rooms as room (room.id)}
		<div
			class={['room', { chosen: isChosen(room) }]}
			style:left={percent(room.area.x, floor.width)}
			style:top={percent(room.area.y, floor.length)}
			style:width={percent(room.area.width, floor.width)}
			style:height={percent(room.area.length, floor.length)}
		>
			{#if mode === 'rooms'}
				<button
					type="button"
					class="body"
					aria-pressed={isChosen(room)}
					onpointerdown={(event) => start(event, room.id, room.area)}
					onpointermove={(event) => dragRoom(event, room)}
					onpointerup={() => (grab = undefined)}
					onpointercancel={() => (grab = undefined)}
					onclick={() => (selected = room.id)}
					onkeydown={(event) => nudge(event, room.area, (to) => moveRoom(plan, floor, room, to))}
				>
					{room.name}
				</button>
			{:else}
				<span class="body">{room.name}</span>
			{/if}
			{#if isChosen(room)}
				<!-- Les boutons Largeur et Longueur du panneau font la même chose au clavier. -->
				<span
					class="corner"
					onpointerdown={(event) =>
						start(event, room.id, { x: room.area.width, y: room.area.length })}
					onpointermove={(event) => dragCorner(event, room)}
					onpointerup={() => (grab = undefined)}
					onpointercancel={() => (grab = undefined)}
				></span>
			{/if}
		</div>
	{/each}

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
				onpointerup={() => (grab = undefined)}
				onpointercancel={() => (grab = undefined)}
				onclick={() => (selected = id)}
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

	.body {
		display: block;
		overflow: hidden;
		width: 100%;
		height: 100%;
		padding: var(--space-1) var(--space-2);
		border: 0;
		background: transparent;
		color: inherit;
		font-size: var(--text-s);
		font-weight: var(--strong);
		line-height: 1.2;
		text-align: start;
	}

	button.body {
		display: flex;
		cursor: grab;
	}

	.body:focus-visible {
		outline-color: currentColor;
		outline-offset: calc(var(--line) * -2);
	}

	.corner {
		position: absolute;
		right: calc(var(--touch) / -2);
		bottom: calc(var(--touch) / -2);
		display: grid;
		width: var(--touch);
		height: var(--touch);
		cursor: nwse-resize;
		place-items: center;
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
