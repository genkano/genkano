import type { Control, Device, DrawnMap, MapPoint, MapZone } from './model';

/** Combien de lignes sont essayées pour poser un nom. */
const TRIES = 16;

/** Le tracé d'une zone, pour un `path` rempli avec `evenodd`. */
export const traceOf = ({ outline }: MapZone) =>
	outline.map((ring) => `M${ring.map((point) => point.join(' ')).join('L')}Z`).join('');

/** Les parties d'une droite qui passent dans la zone. `axis` est la coordonnée qui reste fixe. */
function spansAt({ outline }: MapZone, axis: 0 | 1, at: number): [number, number][] {
	const other = axis === 0 ? 1 : 0;
	const crossings = outline
		.flatMap((ring) =>
			ring.flatMap((a, index) => {
				const b = ring[(index + 1) % ring.length];
				if (a[axis] > at === b[axis] > at) return [];
				const share = (at - a[axis]) / (b[axis] - a[axis]);
				return a[other] + share * (b[other] - a[other]);
			})
		)
		.sort((a, b) => a - b);
	return crossings.flatMap((from, index) =>
		index % 2 === 0 && index + 1 < crossings.length
			? [[from, crossings[index + 1]] as [number, number]]
			: []
	);
}

/** Où écrire le nom d'une zone : là où elle est la plus large, même si elle fait un coude. */
export function labelOf(zone: MapZone): MapPoint {
	const ys = zone.outline.flat().map(([, y]) => y);
	const [top, bottom] = [Math.min(...ys), Math.max(...ys)];
	let best: { room: number; at: MapPoint } = { room: -1, at: zone.outline[0][0] };
	for (let index = 0; index < TRIES; index += 1) {
		const y = top + ((bottom - top) * (index + 0.5)) / TRIES;
		for (const [left, right] of spansAt(zone, 1, y)) {
			const x = (left + right) / 2;
			const column = spansAt(zone, 0, x).find(([from, to]) => from <= y && y <= to);
			if (!column) continue;
			const middle = (column[0] + column[1]) / 2;
			const room = Math.min(right - left, column[1] - column[0]);
			if (room > best.room) best = { room, at: [x, middle] };
		}
	}
	return best.at;
}

/** L'interrupteur qui choisit une zone, s'il existe encore. */
export const switchFor = (device: Device, zone: MapZone): Control | undefined =>
	device.controls?.find(({ id, kind }) => id === zone.control && kind === 'switch');

/** La zone où se trouve l'appareil. */
export function zoneHere({ zones, marks }: DrawnMap): MapZone | undefined {
	const here = marks.find(({ sign }) => sign === 'device');
	if (!here) return undefined;
	const [x, y] = here.at;
	return zones.find((zone) => spansAt(zone, 1, y).some(([from, to]) => from <= x && x <= to));
}
