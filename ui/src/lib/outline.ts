import type { Position, Rect, Room } from './model';

/**
 * Le contour d'une pièce : ses coins, dans l'ordre où les murs les relient. Le mur `i` va du
 * coin `i` au suivant. Les règles sont celles d'`Outline`, dans `crates/model/src/outline.rs`.
 */
export type Corners = Position[];

/** Le plus grand nombre de coins, comme `Outline::MAX_CORNERS`. */
export const MAX_CORNERS = 32;

const after = (corners: Corners, index: number) => corners[(index + 1) % corners.length];
const before = (corners: Corners, index: number) =>
	corners[(index + corners.length - 1) % corners.length];

export const samePoint = (a: Position, b: Position) => a.x === b.x && a.y === b.y;

const middle = (a: Position, b: Position): Position => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 });

/** Les quatre coins d'un rectangle, depuis le haut à gauche. */
export const rectangle = ({ x, y, width, length }: Rect): Corners => [
	{ x, y },
	{ x: x + width, y },
	{ x: x + width, y: y + length },
	{ x, y: y + length }
];

export const cornersOf = (room: Pick<Room, 'area' | 'outline'>): Corners =>
	room.outline ?? rectangle(room.area);

export function wallOf(corners: Corners, index: number): [Position, Position] {
	return [corners[index], after(corners, index)];
}

export function wallLength(corners: Corners, index: number): number {
	const [a, b] = wallOf(corners, index);
	return Math.hypot(b.x - a.x, b.y - a.y);
}

/** Le plus petit rectangle qui contient tous les coins. */
export function boundsOf(corners: Corners): Rect {
	const xs = corners.map(({ x }) => x);
	const ys = corners.map(({ y }) => y);
	const [x, y] = [Math.min(...xs), Math.min(...ys)];
	return { x, y, width: Math.max(...xs) - x, length: Math.max(...ys) - y };
}

/** Le double de la surface : positif si les coins tournent comme une horloge. */
const doubleSurface = (corners: Corners) =>
	corners.reduce((sum, a, index) => {
		const b = after(corners, index);
		return sum + a.x * b.y - b.x * a.y;
	}, 0);

/** La surface, en centimètres carrés. */
export const surfaceOf = (corners: Corners) => Math.abs(doubleSurface(corners)) / 2;

export function isRectangle(corners: Corners): boolean {
	const ideal = rectangle(boundsOf(corners));
	return (
		corners.length === 4 && ideal.every((corner) => corners.some((own) => samePoint(own, corner)))
	);
}

/** De quel côté de la droite `a`-`b` se trouve `c` : positif, négatif, ou nul dessus. */
const turn = (a: Position, b: Position, c: Position) =>
	(b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);

function isOn(a: Position, b: Position, point: Position): boolean {
	return (
		turn(a, b, point) === 0 &&
		point.x >= Math.min(a.x, b.x) &&
		point.x <= Math.max(a.x, b.x) &&
		point.y >= Math.min(a.y, b.y) &&
		point.y <= Math.max(a.y, b.y)
	);
}

/** Les deux murs se traversent, chacun entre ses deux bouts. */
const crosses = (a: Position, b: Position, c: Position, d: Position) =>
	Math.sign(turn(a, b, c)) * Math.sign(turn(a, b, d)) < 0 &&
	Math.sign(turn(c, d, a)) * Math.sign(turn(c, d, b)) < 0;

/** Deux murs ne se touchent qu'à leur coin commun. */
export function isSimple(corners: Corners): boolean {
	const count = corners.length;
	if (count < 3 || count > MAX_CORNERS) return false;
	for (let one = 0; one < count; one += 1) {
		const [a, b] = wallOf(corners, one);
		for (let other = one + 1; other < count; other += 1) {
			const [c, d] = wallOf(corners, other);
			const follows = other === one + 1;
			const closes = one === 0 && other === count - 1;
			if (!closes && isOn(c, d, a)) return false;
			if (!closes && isOn(a, b, d)) return false;
			if (!follows && (isOn(a, b, c) || isOn(c, d, b))) return false;
			if (!follows && !closes && crosses(a, b, c, d)) return false;
		}
	}
	return true;
}

function side(corners: Corners, point: Position): 'inside' | 'border' | 'outside' {
	let inside = false;
	for (let index = 0; index < corners.length; index += 1) {
		const [a, b] = wallOf(corners, index);
		if (isOn(a, b, point)) return 'border';
		if (a.y > point.y !== b.y > point.y && turn(a, b, point) > 0 === b.y > a.y) inside = !inside;
	}
	return inside ? 'inside' : 'outside';
}

/** Le point est dans la pièce, murs compris. */
export const contains = (corners: Corners, point: Position) => side(corners, point) !== 'outside';

/** Un morceau des murs de `own` est à l'intérieur de `other`, ou tous suivent ses murs. */
function enters(own: Corners, other: Corners): boolean {
	let same = true;
	for (let index = 0; index < own.length; index += 1) {
		const [a, b] = wallOf(own, index);
		const away = (point: Position) => Math.abs(point.x - a.x) + Math.abs(point.y - a.y);
		const stops = [a, ...other.filter((corner) => isOn(a, b, corner)), b].sort(
			(one, two) => away(one) - away(two)
		);
		for (let stop = 1; stop < stops.length; stop += 1) {
			if (samePoint(stops[stop - 1], stops[stop])) continue;
			const where = side(other, middle(stops[stop - 1], stops[stop]));
			if (where === 'inside') return true;
			if (where === 'outside') same = false;
		}
	}
	return same;
}

/** Deux pièces partagent une surface. Un mur mitoyen n'en est pas une. */
export function overlaps(one: Corners, other: Corners): boolean {
	const [a, b] = [boundsOf(one), boundsOf(other)];
	if (
		a.x >= b.x + b.width ||
		b.x >= a.x + a.width ||
		a.y >= b.y + b.length ||
		b.y >= a.y + a.length
	)
		return false;
	return (
		one.some((from, index) =>
			other.some((start, second) => crosses(from, after(one, index), start, after(other, second)))
		) ||
		enters(one, other) ||
		enters(other, one)
	);
}

/** Les coins posés sur un mur droit, qui le partagent en deux. */
export const flatCorners = (corners: Corners): Corners =>
	corners.filter(
		(corner, index) => turn(before(corners, index), corner, after(corners, index)) === 0
	);

/** Enlève les coins répétés et ceux qui ne font pas tourner le mur, sauf ceux de `spared`. */
export function tidy(corners: Corners, spared: Corners = []): Corners {
	let kept = corners;
	for (;;) {
		const index = kept.findIndex((corner, index) => {
			const next = after(kept, index);
			if (samePoint(corner, next)) return true;
			const flat = turn(before(kept, index), corner, next) === 0;
			return flat && !spared.some((one) => samePoint(one, corner));
		});
		if (index < 0 || kept.length <= 3) return kept;
		kept = kept.toSpliced(index, 1);
	}
}

/** Le mur qui passe par ce point, ou -1. */
export function wallThrough(corners: Corners, point: Position): number {
	let best = { index: -1, distance: 1 };
	corners.forEach((_, index) => {
		const [a, b] = wallOf(corners, index);
		const near = nearestOn(a, b, point);
		const distance = Math.hypot(near.x - point.x, near.y - point.y);
		if (distance < best.distance) best = { index, distance };
	});
	return best.index;
}

export const wallMiddle = (corners: Corners, index: number) => middle(...wallOf(corners, index));

/** La direction d'un mur, de longueur 1. */
function direction(a: Position, b: Position): Position {
	const length = Math.hypot(b.x - a.x, b.y - a.y) || 1;
	return { x: (b.x - a.x) / length, y: (b.y - a.y) / length };
}

/** La direction dans laquelle un mur se pousse, à angle droit. */
export function wallNormal(corners: Corners, index: number): Position {
	const { x, y } = direction(...wallOf(corners, index));
	return { x: -y, y: x };
}

/** Un coin si plat qu'il ne sert qu'à partager un mur en deux. */
function isFlat(a: Position, corner: Position, b: Position): boolean {
	const length = Math.hypot(b.x - a.x, b.y - a.y);
	return length > 0 && Math.abs(turn(a, b, corner)) / length <= 1;
}

const whole = ({ x, y }: Position): Position => ({ x: Math.round(x), y: Math.round(y) });

/**
 * Pousse un mur de `distance` centimètres, à angle droit. Les murs voisins gardent leur angle et
 * s'allongent. Un voisin dans le même alignement reste en place : un nouveau mur les relie, et un
 * rectangle devient un L.
 */
export function pushWall(corners: Corners, index: number, distance: number): Corners {
	if (distance === 0) return corners;
	const normal = wallNormal(corners, index);
	const [a, b] = wallOf(corners, index);
	const pushed = (corner: Position, neighbour: Position): Position => {
		const along = direction(neighbour, corner);
		const share = along.x * normal.x + along.y * normal.y;
		const way = Math.abs(share) < 0.25 ? normal : { x: along.x / share, y: along.y / share };
		return whole({ x: corner.x + way.x * distance, y: corner.y + way.y * distance });
	};
	const [previous, next] = [before(corners, index), after(corners, index + 1)];
	const start = isFlat(previous, a, b)
		? [a, whole({ x: a.x + normal.x * distance, y: a.y + normal.y * distance })]
		: [pushed(a, previous)];
	const end = isFlat(a, b, next)
		? [whole({ x: b.x + normal.x * distance, y: b.y + normal.y * distance }), b]
		: [pushed(b, next)];
	// Le mur qui ferme la pièce finit au premier coin.
	return corners.flatMap((corner, place) => {
		if (place === index) return start;
		return place === (index + 1) % corners.length ? end : [corner];
	});
}

/**
 * Donne sa longueur à un mur. Tout ce qui est au-delà de son bout se décale avec lui : les autres
 * murs gardent leur direction. `back` décale l'autre côté de la pièce.
 */
export function stretchWall(
	corners: Corners,
	index: number,
	length: number,
	back = false
): Corners {
	const [a, b] = wallOf(corners, index);
	const way = direction(a, b);
	const shift = (axis: 'x' | 'y') => {
		const change = Math.round(Math.abs(way[axis]) * length) - Math.abs(b[axis] - a[axis]);
		const [low, high] = [Math.min(a[axis], b[axis]), Math.max(a[axis], b[axis])];
		if (low === high) return (value: number) => value;
		return back
			? (value: number) => (value <= low ? value - change : value)
			: (value: number) => (value >= high ? value + change : value);
	};
	const [x, y] = [shift('x'), shift('y')];
	return corners.map((corner) => ({ x: x(corner.x), y: y(corner.y) }));
}

/** Partage un mur en deux, par un coin en son milieu. */
export function splitWall(corners: Corners, index: number): Corners {
	return corners.toSpliced(index + 1, 0, whole(wallMiddle(corners, index)));
}

export type Shape = 'rectangle' | 'l' | 't' | 'cut';

/** Une forme courante, aux dimensions de ce rectangle. `round` pose les coins sur la grille. */
export function shaped(shape: Shape, area: Rect, round: (value: number) => number): Corners {
	const at = (x: number, y: number): Position => ({ x: area.x + x, y: area.y + y });
	const { width, length } = area;
	const [halfWidth, halfLength] = [round(width / 2), round(length / 2)];
	switch (shape) {
		case 'rectangle':
			return rectangle(area);
		case 'l':
			return [
				at(0, 0),
				at(halfWidth, 0),
				at(halfWidth, halfLength),
				at(width, halfLength),
				at(width, length),
				at(0, length)
			];
		case 't': {
			const edge = round(width / 4);
			return [
				at(0, 0),
				at(width, 0),
				at(width, halfLength),
				at(width - edge, halfLength),
				at(width - edge, length),
				at(edge, length),
				at(edge, halfLength),
				at(0, halfLength)
			];
		}
		case 'cut': {
			const edge = round(Math.min(width, length) / 3);
			return [at(0, 0), at(width - edge, 0), at(width, edge), at(width, length), at(0, length)];
		}
	}
}

/** La pièce vue dans un miroir, à la même place. */
export function mirrored(corners: Corners, axis: 'x' | 'y'): Corners {
	const area = boundsOf(corners);
	const sum = axis === 'x' ? 2 * area.x + area.width : 2 * area.y + area.length;
	return corners.map((corner) => ({ ...corner, [axis]: sum - corner[axis] })).reverse();
}

function nearestOn(a: Position, b: Position, point: Position): Position {
	const [width, length] = [b.x - a.x, b.y - a.y];
	const square = width ** 2 + length ** 2;
	const share = square === 0 ? 0 : ((point.x - a.x) * width + (point.y - a.y) * length) / square;
	const kept = Math.min(Math.max(share, 0), 1);
	return { x: a.x + kept * width, y: a.y + kept * length };
}

/** Le point de la pièce le plus proche, en centimètres entiers. */
export function nearestInside(corners: Corners, point: Position): Position {
	const asked = whole(point);
	if (contains(corners, asked)) return asked;
	const distance = (one: Position) => Math.hypot(one.x - point.x, one.y - point.y);
	const nearest = (points: Position[]) =>
		points.reduce((best, one) => (distance(one) < distance(best) ? one : best));
	const wall = nearest(corners.map((_, index) => nearestOn(...wallOf(corners, index), point)));
	// Le long d'un mur en biais, le point arrondi peut tomber dehors : un voisin est dedans.
	const around: Position[] = [];
	for (let x = -2; x <= 2; x += 1) {
		for (let y = -2; y <= 2; y += 1) {
			const near = whole({ x: wall.x + x, y: wall.y + y });
			if (contains(corners, near)) around.push(near);
		}
	}
	return nearest(around.length > 0 ? around : corners);
}

/** Le plus grand rectangle trouvé dans la pièce : là où son nom se lit. */
export function innerArea(corners: Corners): Rect {
	const area = boundsOf(corners);
	if (isRectangle(corners)) return area;
	const marks = (start: number, size: number, known: number[]) => {
		const shares = Array.from({ length: 9 }, (_, share) => Math.round(start + (size * share) / 8));
		return [...new Set([...known, ...shares])].sort((a, b) => a - b);
	};
	const xs = marks(
		area.x,
		area.width,
		corners.map(({ x }) => x)
	);
	const ys = marks(
		area.y,
		area.length,
		corners.map(({ y }) => y)
	);
	let best: Rect = { ...corners[0], width: 0, length: 0 };
	for (const [left, x] of xs.entries()) {
		for (const [top, y] of ys.entries()) {
			for (const right of xs.slice(left + 1)) {
				for (const bottom of ys.slice(top + 1)) {
					const width = right - x;
					const length = bottom - y;
					if (width * length <= best.width * best.length) continue;
					const tried = { x, y, width, length };
					if (!holds(corners, tried)) break;
					best = tried;
				}
			}
		}
	}
	return best;
}

/** Le rectangle est tout entier dans la pièce. */
function holds(corners: Corners, area: Rect): boolean {
	const inner = rectangle(area);
	const inside = (point: Position) =>
		point.x > area.x &&
		point.x < area.x + area.width &&
		point.y > area.y &&
		point.y < area.y + area.length;
	return (
		contains(corners, middle(inner[0], inner[2])) &&
		inner.every((corner) => contains(corners, corner)) &&
		!corners.some(inside) &&
		!corners.some((from, index) =>
			inner.some((start, second) =>
				crosses(from, after(corners, index), start, after(inner, second))
			)
		)
	);
}

const percent = (part: number, size: number) => `${+((part / size) * 100).toFixed(3)}%`;

/**
 * La pièce découpée dans son rectangle, pour `clip-path`. Les murs reculent de `--inset` et les
 * coins s'arrondissent de `--rounding`, comme ceux d'une pièce rectangulaire.
 */
export function clipOf(corners: Corners, area = boundsOf(corners)): string {
	const clockwise = doubleSurface(corners) > 0 ? 1 : -1;
	const points = corners.flatMap((corner, index) => {
		const [previous, next] = [before(corners, index), after(corners, index)];
		const [into, out] = [direction(previous, corner), direction(corner, next)];
		const inward = (way: Position) => ({ x: -way.y * clockwise, y: way.x * clockwise });
		const [one, two] = [inward(into), inward(out)];
		// Un coin très pointu ne recule pas sans fin.
		const reach = Math.max(1 + one.x * two.x + one.y * two.y, 0.3);
		const inset = { x: (one.x + two.x) / reach, y: (one.y + two.y) / reach };
		const place = (rounding: Position) => {
			const value = (axis: 'x' | 'y', share: string) =>
				`calc(${share} + ${inset[axis].toFixed(3)} * var(--inset) + ${rounding[axis].toFixed(3)} * var(--rounding))`;
			return `${value('x', percent(corner.x - area.x, area.width))} ${value('y', percent(corner.y - area.y, area.length))}`;
		};
		const shortest = Math.min(
			Math.hypot(corner.x - previous.x, corner.y - previous.y),
			Math.hypot(next.x - corner.x, next.y - corner.y)
		);
		const bend = Math.acos(Math.min(Math.max(into.x * out.x + into.y * out.y, -1), 1));
		if (bend < 0.05) return [place({ x: 0, y: 0 })];
		// Un mur court garde de quoi arrondir ses deux bouts.
		const cut = Math.min(1, shortest / 120, Math.tan(bend / 2));
		const radius = cut / Math.tan(bend / 2);
		const convex = (into.x * out.y - into.y * out.x) * clockwise > 0 ? 1 : -1;
		const center = {
			x: -into.x * cut + one.x * convex * radius,
			y: -into.y * cut + one.y * convex * radius
		};
		const steps = Math.max(2, Math.round(bend / 0.3));
		return Array.from({ length: steps + 1 }, (_, step) => {
			const angle = (bend * step) / steps;
			// Du premier mur vers le second, autour du centre.
			return place({
				x: center.x - one.x * convex * radius * Math.cos(angle) + into.x * radius * Math.sin(angle),
				y: center.y - one.y * convex * radius * Math.cos(angle) + into.y * radius * Math.sin(angle)
			});
		});
	});
	return `polygon(${points.join(', ')})`;
}
