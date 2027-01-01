import { describe, expect, it } from 'vitest';
import { labelOf, switchFor, traceOf, zoneHere } from './map';
import type { Device, DrawnMap, MapZone } from './model';

const square: MapZone = {
	name: 'Cuisine',
	outline: [
		[
			[0, 0],
			[100, 0],
			[100, 100],
			[0, 100]
		]
	],
	control: 'room-3'
};
/** Une équerre : son milieu est dehors. */
const corner: MapZone = {
	name: 'Couloir',
	outline: [
		[
			[100, 0],
			[300, 0],
			[300, 20],
			[140, 20],
			[140, 200],
			[100, 200]
		]
	]
};

describe('le plan dessiné par une extension', () => {
	it('trace chaque contour', () => {
		expect(traceOf(square)).toBe('M0 0L100 0L100 100L0 100Z');
	});

	it('écrit le nom dans la zone', () => {
		expect(labelOf(square)).toEqual([50, 50]);
		const [x, y] = labelOf(corner);
		expect(x).toBe(120);
		expect(y).toBe(100);
	});

	it('évite un trou', () => {
		const hole: [number, number][] = [
			[20, 20],
			[90, 20],
			[90, 80],
			[20, 80]
		];
		const [x, y] = labelOf({ ...square, outline: [...square.outline, hole] });
		expect(x > 20 && x < 90 && y > 20 && y < 80).toBe(false);
	});

	it('sait où est l’appareil', () => {
		const map: DrawnMap = { width: 300, height: 200, zones: [square, corner], marks: [] };
		expect(zoneHere(map)).toBeUndefined();
		const at = (x: number, y: number): DrawnMap => ({
			...map,
			marks: [
				{ sign: 'base', at: [1, 1] },
				{ sign: 'device', at: [x, y] }
			]
		});
		expect(zoneHere(at(120, 150))).toBe(corner);
		expect(zoneHere(at(50, 50))).toBe(square);
		expect(zoneHere(at(200, 150))).toBeUndefined();
	});

	it('ne choisit une zone que par un interrupteur', () => {
		const device = {
			controls: [
				{ id: 'room-3', name: 'Cuisine', kind: 'switch', value: false },
				{ id: 'here', name: 'Pièce', kind: 'text', value: '' }
			]
		} as unknown as Device;
		expect(switchFor(device, square)?.id).toBe('room-3');
		expect(switchFor(device, { ...square, control: 'here' })).toBeUndefined();
		expect(switchFor(device, corner)).toBeUndefined();
	});
});
