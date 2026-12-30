import { LOCALE, several, t } from './i18n';
import type { Floor, Placement, Plan, Position, Rect, Room } from './model';

/** Pas du dessin, en centimètres. */
export const STEP = 10;
/** Le plus petit côté d'une pièce, comme `Floor::MIN_SIDE` dans `crates/model`. */
export const MIN_SIDE = 50;
export const MIN_FLOOR = 200;
export const MAX_FLOOR = 10_000;

export const snap = (value: number) => Math.round(value / STEP) * STEP;

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), max);

/** « 3,5 m » */
export function metres(centimetres: number): string {
	return `${(centimetres / 100).toLocaleString(LOCALE, { minimumFractionDigits: 1 })} m`;
}

/** « 4 pièces, 62 m² » */
export function planSummary(floor: Floor): string {
	const area = floor.rooms.reduce((sum, { area }) => sum + area.width * area.length, 0);
	const count = floor.rooms.length;
	return t('{count} {value}, {value2} m²', {
		count,
		value: several(count) ? t('pièces') : t('pièce'),
		value2: Math.round(area / 10_000)
	});
}

export function overlaps(a: Rect, b: Rect): boolean {
	return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.length && b.y < a.y + a.length;
}

/** Le premier nom libre : `piece-1`, `piece-2`… */
function freeId(prefix: string, taken: string[]): string {
	let number = 1;
	while (taken.includes(`${prefix}-${number}`)) number += 1;
	return `${prefix}-${number}`;
}

/** Une pièce tient ici : dans l'étage, assez grande et sans chevaucher une autre. */
export function fits(floor: Floor, area: Rect, ignored?: string): boolean {
	return (
		area.x >= 0 &&
		area.y >= 0 &&
		area.width >= MIN_SIDE &&
		area.length >= MIN_SIDE &&
		area.x + area.width <= floor.width &&
		area.y + area.length <= floor.length &&
		!floor.rooms.some((room) => room.id !== ignored && overlaps(room.area, area))
	);
}

export function addFloor(plan: Plan): Floor {
	const model = plan.floors.at(-1);
	const floor: Floor = {
		id: freeId(
			'etage',
			plan.floors.map(({ id }) => id)
		),
		name:
			plan.floors.length === 0
				? t('Rez-de-chaussée')
				: t('Étage {length}', { length: plan.floors.length }),
		width: model?.width ?? 1000,
		length: model?.length ?? 1200,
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
export function resizeFloor(floor: Floor, side: 'width' | 'length', change: number) {
	const used = floor.rooms.map(({ area }) =>
		side === 'width' ? area.x + area.width : area.y + area.length
	);
	floor[side] = clamp(floor[side] + change, Math.max(MIN_FLOOR, ...used), MAX_FLOOR);
}

/** Ajoute une pièce à la première place libre, ou rend `null` si l'étage est plein. */
export function addRoom(plan: Plan, floor: Floor): Room | null {
	const ids = plan.floors.flatMap(({ rooms }) => rooms.map(({ id }) => id));
	const id = freeId('piece', ids);
	for (const side of [400, 300, 200, 100, MIN_SIDE]) {
		for (let y = 0; y + side <= floor.length; y += MIN_SIDE) {
			for (let x = 0; x + side <= floor.width; x += MIN_SIDE) {
				const area = { x, y, width: side, length: side };
				if (!fits(floor, area)) continue;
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

/** Déplace une pièce vers cette place, ou s'en approche le plus possible en glissant. */
export function moveRoom(plan: Plan, floor: Floor, room: Room, to: Position) {
	const { x, y } = room.area;
	slide(to.x, x, (x) => tryArea(plan, floor, room, { ...room.area, x }));
	slide(to.y, y, (y) => tryArea(plan, floor, room, { ...room.area, y }));
}

/** Change la taille d'une pièce, jusqu'au premier obstacle. */
export function resizeRoom(
	plan: Plan,
	floor: Floor,
	room: Room,
	size: { width: number; length: number }
) {
	const { width, length } = room.area;
	slide(size.width, width, (width) => tryArea(plan, floor, room, { ...room.area, width }));
	slide(size.length, length, (length) => tryArea(plan, floor, room, { ...room.area, length }));
}

/** Avance pas à pas, pour s'arrêter contre une pièce au lieu de sauter par-dessus. */
function slide(target: number, from: number, step: (value: number) => boolean) {
	const end = snap(target);
	const direction = Math.sign(end - from) * STEP;
	for (let value = from; value !== end;) {
		value = Math.abs(end - value) < STEP ? end : value + direction;
		if (!step(value)) return;
	}
}

function tryArea(plan: Plan, floor: Floor, room: Room, area: Rect): boolean {
	if (!fits(floor, area, room.id)) return false;
	for (const placement of Object.values(plan.placements)) {
		if (placement.room !== room.id) continue;
		// Les appareils suivent leur pièce et restent dedans.
		const { x, y } = placement.position;
		placement.position = inside(area, { x: x + area.x - room.area.x, y: y + area.y - room.area.y });
	}
	room.area = area;
	return true;
}

/** Le point de la pièce le plus proche, en centimètres entiers. */
export function inside(area: Rect, { x, y }: Position): Position {
	return {
		x: clamp(Math.round(x), area.x, area.x + area.width),
		y: clamp(Math.round(y), area.y, area.y + area.length)
	};
}

/** La place d'un appareil posé à ce point, ou `null` hors des pièces. */
export function placementAt(floor: Floor, point: Position): Placement | null {
	const room = floor.rooms.find(({ area }) => {
		const { x, y } = inside(area, point);
		return x === Math.round(point.x) && y === Math.round(point.y);
	});
	return room ? { room: room.id, position: inside(room.area, point) } : null;
}

export function centerOf({ id, area }: Room): Placement {
	const point = { x: area.x + area.width / 2, y: area.y + area.length / 2 };
	return { room: id, position: inside(area, point) };
}
