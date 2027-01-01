import { describe, expect, it } from 'vitest';
import demo from './demo/home.json';
import { lampsOf, lightShare, roomLight, summary, type Lamp } from './lighting';
import { emptyHome, type LiveHome } from './live';
import type { Snapshot } from './model';

const lamp = (on: boolean, brightness: number): Lamp => ({
	id: 'a',
	name: 'A',
	room: 'salon',
	position: { x: 0, y: 0 },
	on,
	brightness,
	available: true,
	busy: false
});

const live: LiveHome = { ...emptyHome(), ...(demo as Snapshot) };

describe('éclairage', () => {
	it('trouve les lampes de la maison simulée, sans les prises', () => {
		const lamps = lampsOf(live);
		expect(lamps).toHaveLength(60);
		expect(lamps.every((item) => !item.id.endsWith('.prise'))).toBe(true);
		expect(lamps.every((item) => item.brightness > 0)).toBe(true);
	});

	it('laisse de côté une lampe masquée', () => {
		const [first] = lampsOf(live);
		const devices = live.home.devices.map((device) => ({
			...device,
			hidden: device.id === first?.id
		}));
		const rest = lampsOf({ ...live, home: { ...live.home, devices } });
		expect(rest).toHaveLength(59);
		expect(rest).not.toContainEqual(first);
	});

	it('ignore les lampes éteintes dans la lumière d’une pièce', () => {
		expect(roomLight([])).toBe(0);
		expect(roomLight([lamp(false, 80)])).toBe(0);
		expect(roomLight([lamp(true, 40), lamp(true, 80), lamp(false, 100)])).toBe(60);
	});

	it('garde une pièce faiblement éclairée distincte d’une pièce éteinte', () => {
		expect(lightShare(0)).toBe(0);
		expect(lightShare(1)).toBeGreaterThan(70);
		expect(lightShare(100)).toBe(100);
	});

	it('accorde le résumé', () => {
		expect([0, 1, 2].map(summary)).toEqual([
			'Tout est éteint',
			'1 pièce allumée',
			'2 pièces allumées'
		]);
	});
});
