import { describe, expect, it } from 'vitest';
import {
	clipOf,
	contains,
	innerArea,
	isSimple,
	nearestInside,
	overlaps,
	rectangle,
	shaped,
	surfaceOf,
	type Corners
} from './outline';

const points = (...pairs: [number, number][]): Corners => pairs.map(([x, y]) => ({ x, y }));
const L = points([0, 0], [200, 0], [200, 200], [400, 200], [400, 400], [0, 400]);
const rect = (x: number, y: number, width: number, length: number) =>
	rectangle({ x, y, width, length });

describe('le contour d’une pièce', () => {
	// Les mêmes cas que dans `crates/model/src/outline.rs`.
	it('refuse des murs qui se croisent', () => {
		expect(isSimple(L)).toBe(true);
		for (const crossed of [
			points([0, 0], [100, 0]),
			points([0, 0], [100, 100], [100, 0], [0, 100]),
			points([0, 0], [100, 0], [100, 0], [0, 100]),
			points([0, 0], [100, 0], [50, 0], [50, 100]),
			points([0, 0], [100, 0], [100, 100], [50, 0], [0, 100]),
			points([0, 0], [100, 0], [200, 0])
		]) {
			expect(isSimple(crossed), JSON.stringify(crossed)).toBe(false);
		}
	});

	it.each<[Corners, boolean]>([
		[rect(200, 0, 200, 200), false],
		[rect(199, 0, 200, 200), true],
		[rect(400, 0, 100, 400), false],
		[rect(50, 250, 20, 20), true],
		[rect(0, 0, 400, 400), true],
		[L, true],
		[L.toReversed(), true],
		[rect(50, 0, 50, 500), true],
		[points([200, 0], [400, 0], [400, 200]), false],
		[points([200, 0], [400, 200], [199, 200]), true]
	])('%j chevauche un L : %s', (other, expected) => {
		expect(overlaps(L, other)).toBe(expected);
		expect(overlaps(other, L)).toBe(expected);
	});

	it('mesure sa surface', () => {
		expect(surfaceOf(L)).toBe(120_000);
		expect(surfaceOf(L.toReversed())).toBe(120_000);
	});

	it('trouve où écrire le nom', () => {
		const inner = innerArea(L);
		expect(inner.width * inner.length).toBe(80_000);
		const triangle = points([0, 0], [400, 0], [0, 400]);
		const { x, y, width, length } = innerArea(triangle);
		expect(width * length).toBeGreaterThan(30_000);
		expect(contains(triangle, { x: x + width, y: y + length })).toBe(true);
	});

	it('ramène un point à l’intérieur, en centimètres entiers', () => {
		const slanted = points([0, 0], [397, 0], [13, 401]);
		for (let x = 0; x <= 400; x += 7) {
			const near = nearestInside(slanted, { x, y: 390 });
			if (!contains(slanted, near)) throw new Error(JSON.stringify(near));
		}
		expect(nearestInside(L, { x: 300, y: 190 })).toEqual({ x: 300, y: 200 });
	});

	it('se découpe dans son rectangle', () => {
		const clip = clipOf(shaped('cut', { x: 50, y: 50, width: 400, length: 400 }, Math.round));
		expect(clip).toMatch(/^polygon\(calc\(/);
		expect(clip).not.toMatch(/NaN|Infinity/);
		// Le premier coin recule de la moitié du mur, vers l’intérieur.
		expect(clip).toContain('calc(0% + 1.000 * var(--inset)');
	});
});
