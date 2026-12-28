import { describe, expect, it } from 'vitest';
import type { Plan } from './model';
import * as edit from './plan';

/** Deux pièces de 4 m côte à côte, avec un appareil au centre de la première. */
function draft() {
	const plan: Plan = { floors: [], placements: {} };
	const floor = edit.addFloor(plan);
	const first = edit.addRoom(plan, floor)!;
	const second = edit.addRoom(plan, floor)!;
	plan.placements.lampe = edit.centerOf(first);
	return { plan, floor, first, second };
}

describe('dessin du plan', () => {
	it('ajoute les pièces côte à côte', () => {
		const { first, second } = draft();
		expect(first.area).toEqual({ x: 0, y: 0, width: 400, length: 400 });
		expect(second.area).toEqual({ x: 400, y: 0, width: 400, length: 400 });
		expect(second.id).not.toBe(first.id);
	});

	it('arrête une pièce contre sa voisine', () => {
		const { plan, floor, second } = draft();
		edit.moveRoom(plan, floor, second, { x: 40, y: 0 });
		expect(second.area.x).toBe(400);
		edit.moveRoom(plan, floor, second, { x: 9000, y: 203 });
		expect(second.area).toMatchObject({ x: 600, y: 200 });
	});

	it('n’agrandit pas une pièce par-dessus une autre', () => {
		const { plan, floor, first } = draft();
		edit.resizeRoom(plan, floor, first, { width: 600, length: 500 });
		expect(first.area).toMatchObject({ width: 400, length: 500 });
		edit.resizeRoom(plan, floor, first, { width: 0, length: 0 });
		expect(first.area).toMatchObject({ width: 50, length: 50 });
	});

	it('emporte les appareils avec leur pièce', () => {
		const { plan, floor, first } = draft();
		edit.moveRoom(plan, floor, first, { x: 0, y: 300 });
		expect(plan.placements.lampe.position).toEqual({ x: 200, y: 500 });
		edit.resizeRoom(plan, floor, first, { width: 100, length: 100 });
		expect(plan.placements.lampe.position).toEqual({ x: 100, y: 400 });
	});

	it('libère les appareils d’une pièce ou d’un étage retiré', () => {
		const { plan, floor, first, second } = draft();
		plan.placements.prise = edit.centerOf(second);
		edit.removeRoom(plan, floor, first);
		expect(Object.keys(plan.placements)).toEqual(['prise']);
		edit.removeFloor(plan, floor);
		expect(plan).toEqual({ floors: [], placements: {} });
	});

	it('ne coupe pas une pièce en réduisant l’étage', () => {
		const { floor } = draft();
		edit.resizeFloor(floor, 'width', -5000);
		edit.resizeFloor(floor, 'length', 50);
		expect(floor).toMatchObject({ width: 800, length: 1250 });
	});

	it('dit quand l’étage est plein', () => {
		const { plan, floor, first } = draft();
		edit.removeRoom(plan, floor, floor.rooms[1]);
		edit.resizeRoom(plan, floor, first, { width: 1000, length: 1200 });
		expect(edit.addRoom(plan, floor)).toBeNull();
	});

	it('trouve la pièce sous un point', () => {
		const { floor, second } = draft();
		expect(edit.placementAt(floor, { x: 500.4, y: 20 })).toEqual({
			room: second.id,
			position: { x: 500, y: 20 }
		});
		expect(edit.placementAt(floor, { x: 500, y: 900 })).toBeNull();
	});

	it('écrit les mesures en français', () => {
		const { floor } = draft();
		expect(edit.metres(350)).toBe('3,5 m');
		expect(edit.planSummary(floor)).toBe('2 pièces, 32 m²');
	});
});
