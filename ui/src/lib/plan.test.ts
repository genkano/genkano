import { describe, expect, it } from 'vitest';
import type { Plan } from './model';
import * as edit from './plan';

/** Deux pièces de 4 m côte à côte, avec un appareil au centre de la première. */
function draft() {
	const plan: Plan = { floors: [], placements: {} };
	const floor = edit.addFloor(plan, 'metric');
	const first = edit.addRoom(plan, floor, 'metric')!;
	const second = edit.addRoom(plan, floor, 'metric')!;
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
		edit.moveRoom(plan, floor, second, { x: 40, y: 0 }, 'metric');
		expect(second.area.x).toBe(400);
		edit.moveRoom(plan, floor, second, { x: 9000, y: 203 }, 'metric');
		expect(second.area).toMatchObject({ x: 600, y: 200 });
	});

	it('n’agrandit pas une pièce par-dessus une autre', () => {
		const { plan, floor, first } = draft();
		edit.resizeRoom(plan, floor, first, 'width', 600);
		edit.resizeRoom(plan, floor, first, 'length', 500);
		expect(first.area).toMatchObject({ width: 400, length: 500 });
		edit.resizeRoom(plan, floor, first, 'width', 0);
		edit.resizeRoom(plan, floor, first, 'length', 0);
		expect(first.area).toMatchObject({ width: 50, length: 50 });
	});

	it('emporte les appareils avec leur pièce', () => {
		const { plan, floor, first } = draft();
		edit.moveRoom(plan, floor, first, { x: 0, y: 300 }, 'metric');
		expect(plan.placements.lampe.position).toEqual({ x: 200, y: 500 });
		edit.resizeRoom(plan, floor, first, 'width', 100);
		edit.resizeRoom(plan, floor, first, 'length', 100);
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
		edit.resizeFloor(floor, 'length', 1250);
		expect(floor).toMatchObject({ width: 800, length: 1250 });
	});

	it('dit quand l’étage est plein', () => {
		const { plan, floor, first } = draft();
		edit.removeRoom(plan, floor, floor.rooms[1]);
		edit.resizeRoom(plan, floor, first, 'width', 1000);
		edit.resizeRoom(plan, floor, first, 'length', 1200);
		expect(edit.addRoom(plan, floor, 'metric')).toBeNull();
	});

	it('trouve la pièce sous un point', () => {
		const { floor, second } = draft();
		expect(edit.placementAt(floor, { x: 500.4, y: 20 })).toEqual({
			room: second.id,
			position: { x: 500, y: 20 }
		});
		expect(edit.placementAt(floor, { x: 500, y: 900 })).toBeNull();
	});

	it('compte la surface dans l’unité choisie', () => {
		const { plan, floor, first } = draft();
		expect(edit.planSummary(floor, 'metric')).toBe('2 pièces, 32\u00a0m²');
		edit.reshape(plan, floor, first, 'l', 'metric');
		expect(edit.planSummary(floor, 'metric')).toBe('2 pièces, 28\u00a0m²');
		expect(edit.planSummary(floor, 'imperial')).toBe('2 pièces, 301\u00a0pi²');
	});
});

describe('une pièce de toute forme', () => {
	const at = (x: number, y: number) => ({ x, y });
	const wall = (index: number) => ({ kind: 'wall' as const, index });
	const corner = (index: number) => ({ kind: 'corner' as const, index });

	it('devient un L en poussant la moitié d’un mur, puis redevient un rectangle', () => {
		const { plan, floor, first } = draft();
		expect(edit.addCorner(plan, floor, first, 0)).toEqual(corner(1));
		const held = edit.grip(first, wall(1));
		const part = edit.drag(plan, floor, first, held, at(300, 148), 'metric');
		expect(first.outline).toEqual([
			at(0, 0),
			at(200, 0),
			at(200, 150),
			at(400, 150),
			at(400, 400),
			at(0, 400)
		]);
		expect(part).toEqual(wall(2));
		edit.drag(plan, floor, first, held, at(300, 2), 'metric');
		expect(edit.finished(plan).floors[0].rooms[0]).toEqual({
			id: first.id,
			name: first.name,
			area: { x: 0, y: 0, width: 400, length: 400 }
		});
	});

	it('garde les autres coins ajoutés en poussant un mur', () => {
		const { plan, floor, first } = draft();
		edit.addCorner(plan, floor, first, 0);
		edit.addCorner(plan, floor, first, 1);
		// Le milieu recule : la pièce prend la forme d’un U.
		edit.drag(plan, floor, first, edit.grip(first, wall(1)), at(250, 200), 'metric');
		expect(first.outline).toHaveLength(8);
		expect(first.outline?.slice(1, 5)).toEqual([
			at(200, 0),
			at(200, 200),
			at(300, 200),
			at(300, 0)
		]);
	});

	it('met un mur en biais sans entrer chez la voisine', () => {
		const { plan, floor, first } = draft();
		const held = edit.grip(first, corner(1));
		edit.drag(plan, floor, first, held, at(600, 0), 'metric');
		expect(first.area.width).toBe(400);
		edit.drag(plan, floor, first, held, at(298, 0), 'metric');
		expect(first.outline?.[1]).toEqual(at(300, 0));
		expect(edit.placementAt(floor, at(390, 10))).toBeNull();
	});

	it('pousse un pan coupé en gardant son angle', () => {
		const { plan, floor, first } = draft();
		edit.reshape(plan, floor, first, 'cut', 'metric');
		expect(first.outline?.slice(1, 3)).toEqual([at(270, 0), at(400, 130)]);
		edit.drag(plan, floor, first, edit.grip(first, wall(1)), at(300, 100), 'metric');
		const [a, b] = first.outline!.slice(1, 3);
		expect(a.y).toBe(0);
		expect(b.x).toBe(400);
		expect(400 - a.x).toBe(b.y);
		expect(a.x).toBeLessThan(270);
	});

	it('se glisse dans le coin libre d’un L', () => {
		const { plan, floor, first, second } = draft();
		edit.reshape(plan, floor, first, 'l', 'metric');
		edit.resizeRoom(plan, floor, second, 'width', 200);
		edit.resizeRoom(plan, floor, second, 'length', 200);
		edit.moveRoom(plan, floor, second, at(200, 0), 'metric');
		expect(second.area).toEqual({ x: 200, y: 0, width: 200, length: 200 });
		// Le L ne peut plus redevenir un rectangle, ni se retourner sur sa voisine.
		expect(edit.reshape(plan, floor, first, 'rectangle', 'metric')).toBe(false);
		expect(edit.mirror(plan, floor, first, 'x')).toBe(false);
		expect(first.outline).toHaveLength(6);
	});

	it('donne à chaque mur sa longueur', () => {
		const { plan, floor, first, second } = draft();
		edit.removeRoom(plan, floor, second);
		edit.reshape(plan, floor, first, 'l', 'metric');
		expect(edit.resizeWall(plan, floor, first, 0, 381)).toBe(true);
		expect(edit.resizeWall(plan, floor, first, 2, 152)).toBe(true);
		expect(first.outline).toEqual([
			at(0, 0),
			at(381, 0),
			at(381, 200),
			at(533, 200),
			at(533, 400),
			at(0, 400)
		]);
		expect(edit.resizeWall(plan, floor, first, 0, 5000)).toBe(false);
		expect(first.area.width).toBe(1000);
	});

	it('perd un coin, mais garde au moins un triangle', () => {
		const { plan, floor, first } = draft();
		expect(edit.removeCorner(plan, floor, first, 1)).toBe(true);
		expect(first.outline).toHaveLength(3);
		expect(edit.removeCorner(plan, floor, first, 1)).toBe(false);
	});

	it('grandit vers la gauche quand la droite est prise', () => {
		const { plan, floor, second } = draft();
		edit.moveRoom(plan, floor, second, at(600, 0), 'metric');
		expect(edit.resizeRoom(plan, floor, second, 'width', 500)).toBe(true);
		expect(second.area).toMatchObject({ x: 500, width: 500 });
	});

	it('garde les appareils à l’intérieur, même contre un mur en biais', () => {
		const { plan, floor, first } = draft();
		plan.placements.lampe.position = at(390, 7);
		edit.drag(plan, floor, first, edit.grip(first, corner(1)), at(130, 0), 'metric');
		const { position } = plan.placements.lampe;
		expect(edit.placementAt(floor, position)?.room).toBe(first.id);
	});

	it('se colle à une voisine mesurée en pouces', () => {
		const { plan, floor, first, second } = draft();
		edit.resizeRoom(plan, floor, first, 'width', 381);
		edit.moveRoom(plan, floor, second, at(200, 0), 'metric');
		expect(second.area.x).toBe(381);
	});
});
