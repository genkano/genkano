import { several, t } from './i18n';
import { RULERS, writtenSurface, type Lengths } from './length';
import type { Floor, Placement, Plan, Position, Rect, Room } from './model';
import {
	boundsOf,
	contains,
	cornersOf,
	flatCorners,
	innerArea,
	isRectangle,
	isSimple,
	mirrored,
	nearestInside,
	overlaps,
	pushWall,
	rectangle,
	samePoint,
	shaped,
	splitWall,
	stretchWall,
	surfaceOf,
	tidy,
	wallLength,
	wallMiddle,
	wallNormal,
	wallOf,
	wallThrough,
	type Corners,
	type Shape
} from './outline';

/** Pas d'un geste, en centimètres, avant de s'approcher au centimètre près d'un obstacle. */
const STEP = 10;
/** Le plus petit côté d'une pièce, comme `Floor::MIN_SIDE` dans `crates/model`. */
export const MIN_SIDE = 50;
export const MIN_FLOOR = 200;
export const MAX_FLOOR = 10_000;

/** Un coin ou un mur de la pièce choisie. */
export interface Part {
	kind: 'corner' | 'wall';
	index: number;
}

/** Un geste en cours, depuis le contour de départ : revenir en arrière le retrouve exactement. */
export interface Grip {
	corners: Corners;
	part: Part;
	/** Où le coin est arrivé. */
	at: Position;
	/** De combien le mur a été poussé. */
	pushed: number;
}

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), max);

/** Le point de la grille le plus proche, en centimètres entiers. */
export const snap = (value: number, grid: number) => Math.round(Math.round(value / grid) * grid);

/** « 4 pièces, 62 m² » */
export function planSummary(floor: Floor, lengths: Lengths): string {
	const surface = floor.rooms.reduce((sum, room) => sum + surfaceOf(cornersOf(room)), 0);
	const count = floor.rooms.length;
	return t('{count} {value}, {surface}', {
		count,
		value: several(count) ? t('pièces') : t('pièce'),
		surface: writtenSurface(surface, lengths)
	});
}

/** Le premier nom libre : `piece-1`, `piece-2`… */
function freeId(prefix: string, taken: string[]): string {
	let number = 1;
	while (taken.includes(`${prefix}-${number}`)) number += 1;
	return `${prefix}-${number}`;
}

/** Une pièce tient ici : dans l'étage, assez grande et sans chevaucher une autre. */
export function fits(floor: Floor, corners: Corners, ignored?: string): boolean {
	const area = boundsOf(corners);
	return (
		area.x >= 0 &&
		area.y >= 0 &&
		area.width >= MIN_SIDE &&
		area.length >= MIN_SIDE &&
		area.x + area.width <= floor.width &&
		area.y + area.length <= floor.length &&
		isSimple(corners) &&
		2 * surfaceOf(corners) >= MIN_SIDE ** 2 &&
		!floor.rooms.some((room) => room.id !== ignored && overlaps(cornersOf(room), corners))
	);
}

export function addFloor(plan: Plan, lengths: Lengths): Floor {
	const { width, length } = plan.floors.at(-1) ?? RULERS[lengths].floor;
	const floor: Floor = {
		id: freeId(
			'etage',
			plan.floors.map(({ id }) => id)
		),
		name:
			plan.floors.length === 0
				? t('Rez-de-chaussée')
				: t('Étage {length}', { length: plan.floors.length }),
		width,
		length,
		rooms: []
	};
	plan.floors.push(floor);
	return floor;
}

export function removeFloor(plan: Plan, floor: Floor) {
	for (const room of [...floor.rooms]) removeRoom(plan, floor, room);
	plan.floors = plan.floors.filter(({ id }) => id !== floor.id);
}

/** Change un côté de l'étage, sans couper une pièce. */
export function resizeFloor(floor: Floor, side: 'width' | 'length', size: number) {
	const used = floor.rooms.map(({ area }) =>
		side === 'width' ? area.x + area.width : area.y + area.length
	);
	floor[side] = clamp(Math.round(size), Math.max(MIN_FLOOR, ...used), MAX_FLOOR);
}

/** Ajoute une pièce à la première place libre, ou rend `null` si l'étage est plein. */
export function addRoom(plan: Plan, floor: Floor, lengths: Lengths): Room | null {
	const ids = plan.floors.flatMap(({ rooms }) => rooms.map(({ id }) => id));
	const id = freeId('piece', ids);
	const known = marks(floor);
	const places = (size: number, edges: number[]) => {
		const regular = Array.from({ length: Math.ceil(size / MIN_SIDE) }, (_, at) => at * MIN_SIDE);
		return [...new Set([...regular, ...edges])].sort((a, b) => a - b);
	};
	const [xs, ys] = [places(floor.width, known.x), places(floor.length, known.y)];
	for (const side of RULERS[lengths].sides) {
		for (const y of ys) {
			for (const x of xs) {
				const area = { x, y, width: side, length: side };
				if (!fits(floor, rectangle(area))) continue;
				floor.rooms.push({
					id,
					name: t('Pièce {value}', { value: id.slice('piece-'.length) }),
					area
				});
				// L'élément du tableau, que Svelte suit, et non l'objet d'origine.
				return floor.rooms[floor.rooms.length - 1];
			}
		}
	}
	return null;
}

/** Retire une pièce. Ses appareils redeviennent à placer. */
export function removeRoom(plan: Plan, floor: Floor, room: Room) {
	floor.rooms = floor.rooms.filter(({ id }) => id !== room.id);
	for (const [device, placement] of Object.entries(plan.placements)) {
		if (placement.room === room.id) delete plan.placements[device];
	}
}

/** Les lignes qui attirent un geste : les bords de l'étage et les coins des autres pièces. */
function marks(floor: Floor, ignored?: string): { x: number[]; y: number[] } {
	const corners = floor.rooms.filter(({ id }) => id !== ignored).flatMap(cornersOf);
	return {
		x: [0, floor.width, ...corners.map(({ x }) => x)],
		y: [0, floor.length, ...corners.map(({ y }) => y)]
	};
}

/** La ligne la plus proche si elle est à portée, sinon la grille. */
function attracted(value: number, lines: number[], grid: number): number {
	const away = (line: number) => Math.abs(line - value);
	const nearest = lines.reduce((best, line) => (away(line) < away(best) ? line : best), Infinity);
	return away(nearest) <= grid / 2 ? nearest : snap(value, grid);
}

/** Déplace une pièce vers cette place, ou s'en approche le plus possible en glissant. */
export function moveRoom(plan: Plan, floor: Floor, room: Room, to: Position, lengths: Lengths) {
	const { grid } = RULERS[lengths];
	const known = marks(floor, room.id);
	for (const [axis, size] of [
		['x', room.area.width],
		['y', room.area.length]
	] as const) {
		// Le bord de gauche ou celui de droite se colle à une voisine.
		const lines = [...known[axis], ...known[axis].map((line) => line - size)];
		const from = room.area[axis];
		const origin = cornersOf(room);
		slide(attracted(to[axis], lines, grid), from, (value) =>
			tryShape(
				plan,
				floor,
				room,
				origin.map((corner) => ({ ...corner, [axis]: corner[axis] + value - from })),
				{ x: 0, y: 0, [axis]: value - room.area[axis] }
			)
		);
	}
}

/** Change la taille d'une pièce rectangulaire, jusqu'au premier obstacle. Rend `false` s'il y en a un. */
export const resizeRoom = (
	plan: Plan,
	floor: Floor,
	room: Room,
	side: 'width' | 'length',
	size: number
): boolean => resizeWall(plan, floor, room, side === 'width' ? 0 : 1, size);

/** Tient un coin ou un mur, pour le tirer ensuite avec `drag`. */
export function grip(room: Room, part: Part): Grip {
	const corners = cornersOf(room).map(({ x, y }) => ({ x, y }));
	const at = part.kind === 'corner' ? corners[part.index] : wallMiddle(corners, part.index);
	return { corners, part, at, pushed: 0 };
}

/** Tire un coin ou un mur vers ce point, jusqu'au premier obstacle. Rend ce qu'il est devenu. */
export function drag(
	plan: Plan,
	floor: Floor,
	room: Room,
	held: Grip,
	to: Position,
	lengths: Lengths
): Part {
	const pull = held.part.kind === 'corner' ? dragCorner : dragWall;
	return pull(plan, floor, room, held, to, RULERS[lengths].grid);
}

function dragCorner(
	plan: Plan,
	floor: Floor,
	room: Room,
	held: Grip,
	to: Position,
	grid: number
): Part {
	const known = marks(floor, room.id);
	const others = held.corners.toSpliced(held.part.index, 1);
	for (const axis of ['x', 'y'] as const) {
		const lines = [...known[axis], ...others.map((corner) => corner[axis])];
		slide(attracted(to[axis], lines, grid), held.at[axis], (value) => {
			const at: Position = { ...held.at, [axis]: value };
			if (!tryShape(plan, floor, room, held.corners.with(held.part.index, at))) return false;
			held.at = at;
			return true;
		});
	}
	// Un contour redevenu un rectangle numérote ses coins autrement.
	const index = cornersOf(room).findIndex((corner) => samePoint(corner, held.at));
	return { kind: 'corner', index };
}

function dragWall(
	plan: Plan,
	floor: Floor,
	room: Room,
	held: Grip,
	to: Position,
	grid: number
): Part {
	const { corners, part } = held;
	const [a, b] = wallOf(corners, part.index);
	const normal = wallNormal(corners, part.index);
	const from = wallMiddle(corners, part.index);
	const asked = (to.x - from.x) * normal.x + (to.y - from.y) * normal.y;
	const axis = a.y === b.y ? 'y' : a.x === b.x ? 'x' : undefined;
	let distance = snap(asked, grid);
	if (axis) {
		const lines = [...marks(floor, room.id)[axis], ...corners.map((corner) => corner[axis])];
		distance = (attracted(a[axis] + asked * normal[axis], lines, grid) - a[axis]) * normal[axis];
	}
	const spared = flatCorners(corners);
	slide(distance, held.pushed, (value) => {
		if (!tryShape(plan, floor, room, tidy(pushWall(corners, part.index, value), spared)))
			return false;
		held.pushed = value;
		return true;
	});
	// Des murs ont pu apparaître ou disparaître : celui-ci se retrouve par sa place.
	const index = wallThrough(cornersOf(room), {
		x: from.x + normal.x * held.pushed,
		y: from.y + normal.y * held.pushed
	});
	return { kind: 'wall', index: Math.max(index, 0) };
}

/** Donne sa longueur à un mur, jusqu'au premier obstacle. Rend `false` s'il y en a un. */
export function resizeWall(
	plan: Plan,
	floor: Floor,
	room: Room,
	index: number,
	length: number
): boolean {
	const origin = cornersOf(room).map(({ x, y }) => ({ x, y }));
	const from = wallLength(origin, index);
	let reached = from;
	for (const back of [false, true]) {
		const done = slide(length, reached, (value) => {
			const moved = stretchWall(origin, index, value, back);
			if (!tryShape(plan, floor, room, moved)) return false;
			reached = value;
			return true;
		});
		if (done) return true;
		// Plus de place à droite ou en bas : la pièce grandit de l'autre côté.
	}
	return false;
}

/** Partage un mur en deux. Rend le nouveau coin, ou `null` si la pièce en a déjà trop. */
export function addCorner(plan: Plan, floor: Floor, room: Room, wall: number): Part | null {
	const done = tryShape(plan, floor, room, splitWall(cornersOf(room), wall));
	return done ? { kind: 'corner', index: wall + 1 } : null;
}

export function removeCorner(plan: Plan, floor: Floor, room: Room, index: number): boolean {
	return tryShape(plan, floor, room, cornersOf(room).toSpliced(index, 1));
}

/** Donne une forme courante à la pièce, sans changer la place qu'elle occupe. */
export function reshape(
	plan: Plan,
	floor: Floor,
	room: Room,
	shape: Shape,
	lengths: Lengths
): boolean {
	const { grid } = RULERS[lengths];
	return tryShape(
		plan,
		floor,
		room,
		shaped(shape, room.area, (value) => snap(value, grid))
	);
}

export function mirror(plan: Plan, floor: Floor, room: Room, axis: 'x' | 'y'): boolean {
	return tryShape(plan, floor, room, mirrored(cornersOf(room), axis));
}

/** Le plan à enregistrer : sans les coins ajoutés sur un mur et jamais tirés. */
export function finished(plan: Plan): Plan {
	return {
		...plan,
		floors: plan.floors.map((floor) => ({
			...floor,
			rooms: floor.rooms.map(({ outline, ...room }) => {
				const kept = outline && tidy(outline);
				return kept && !isRectangle(kept) ? { ...room, outline: kept } : room;
			})
		}))
	};
}

/**
 * Avance pas à pas, pour s'arrêter contre une pièce au lieu de sauter par-dessus.
 * Rend `false` si un obstacle l'a arrêté avant la fin.
 */
function slide(end: number, from: number, step: (value: number) => boolean): boolean {
	const direction = Math.sign(end - from);
	let value = from;
	for (let stride = STEP; value !== end;) {
		const next = Math.abs(end - value) <= stride ? end : value + direction * stride;
		if (step(next)) value = next;
		else if (stride === STEP) stride = 1;
		else return false;
	}
	return true;
}

/** Donne ce contour à la pièce, s'il tient. `shift` est le déplacement de toute la pièce. */
function tryShape(
	plan: Plan,
	floor: Floor,
	room: Room,
	corners: Corners,
	shift: Position = { x: 0, y: 0 }
): boolean {
	if (!fits(floor, corners, room.id)) return false;
	for (const placement of Object.values(plan.placements)) {
		if (placement.room !== room.id) continue;
		// Les appareils suivent leur pièce et restent dedans.
		const { x, y } = placement.position;
		placement.position = nearestInside(corners, { x: x + shift.x, y: y + shift.y });
	}
	room.area = boundsOf(corners);
	if (isRectangle(corners)) delete room.outline;
	else room.outline = corners;
	return true;
}

/** La place d'un appareil posé à ce point, ou `null` hors des pièces. */
export function placementAt(floor: Floor, point: Position): Placement | null {
	const position = { x: Math.round(point.x), y: Math.round(point.y) };
	const room = floor.rooms.find((room) => contains(cornersOf(room), position));
	return room ? { room: room.id, position } : null;
}

const center = ({ x, y, width, length }: Rect): Position => ({
	x: x + width / 2,
	y: y + length / 2
});

export function centerOf(room: Room): Placement {
	const corners = cornersOf(room);
	return { room: room.id, position: nearestInside(corners, center(innerArea(corners))) };
}
