import { describe, expect, it } from 'vitest';
import {
	before,
	comparison,
	energy,
	markOf,
	sharesOf,
	SPANS,
	stretch,
	total,
	totals
} from './energy';
import type { Used } from './model';

/** Mercredi 30 décembre 2026, 14 h 20. */
const NOW = new Date(2026, 11, 30, 14, 20);
const plain = (text?: string) => text?.replace(/\s/g, ' ');

describe('énergie', () => {
	it('découpe une durée en barres', () => {
		const counts = SPANS.map(({ value }) => stretch(value, NOW, 0).edges.length - 1);
		expect(counts).toEqual([24, 7, 31, 12]);
		const week = stretch('week', NOW, 0).edges;
		expect([week[0], week[7]]).toEqual([new Date(2026, 11, 28), new Date(2027, 0, 4)]);
		expect(stretch('month', NOW, 10).edges).toHaveLength(29);
	});

	it('nomme les durées', () => {
		const name = (span: Parameters<typeof stretch>[0], back: number) =>
			plain(stretch(span, NOW, back).name);
		expect([name('day', 0), name('day', 1), name('day', 2)]).toEqual([
			'Aujourd’hui',
			'Hier',
			'Lundi 28 décembre'
		]);
		expect(name('week', 2)).toMatch(/^14.20 décembre$/);
		expect([name('month', 12), name('year', 1)]).toEqual(['Décembre 2025', '2025']);
	});

	it('compare au même avancement', () => {
		const at = (day: number, hour = 0) => new Date(2026, 11, day, hour);
		expect(before('day', NOW, 0)).toEqual([at(29), at(29, 1), at(29, 15)]);
		expect(before('day', NOW, 1)).toEqual([at(28), at(28, 1), at(29)]);
		// Juste après minuit, une heure suffit.
		expect(before('day', at(30), 0)).toEqual([at(29), at(29, 1)]);
		// Le 30 mars n'a pas d'équivalent en février : le mois entier compte.
		const march = before('month', new Date(2026, 2, 30, 14), 0);
		expect([march[0], march.at(-1)]).toEqual([new Date(2026, 1), new Date(2026, 2)]);
		const used = (...joules: number[]) => [{ device: 'a', joules }];
		expect(plain(comparison('day', 0, 88, used(10, 90)))).toBe(
			'12 % de moins qu’hier à la même heure'
		);
		expect(comparison('week', 1, 100, used(10, 90))).toBe('Autant que la semaine d’avant');
		// Mesurée en partie seulement, la durée d'avant tromperait.
		expect(comparison('month', 1, 100, used(0, 20))).toBeUndefined();
	});

	it('choisit une unité lisible', () => {
		const shown = [0, 640, 999.6, 8240, 123_456].map((hours) => plain(energy(hours * 3600)));
		expect(shown).toEqual(['0 Wh', '640 Wh', '1 kWh', '8,2 kWh', '123 kWh']);
	});

	it('garde des repères espacés', () => {
		const marks = (span: Parameters<typeof stretch>[0]) =>
			stretch(span, NOW, 0)
				.edges.slice(0, -1)
				.map((edge) => markOf(span, edge))
				.filter(Boolean);
		expect(marks('day')).toEqual(['0 h', '6 h', '12 h', '18 h']);
		expect(marks('month')).toEqual(['1', '6', '11', '16', '21', '26']);
	});

	it('partage le total entre appareils ou entre pièces', () => {
		const area = { x: 0, y: 0, width: 1, length: 1 };
		const at = (room: string) => ({ room, position: { x: 0, y: 0 } });
		const home = {
			floors: [
				{ id: 'f', name: 'F', width: 1, length: 1, rooms: [{ id: 'salon', name: 'Salon', area }] }
			],
			devices: [
				{ id: 'tv', name: 'Télé', placement: at('salon'), capabilities: [] },
				{ id: 'box', name: 'Box', placement: at('salon'), capabilities: [] },
				{ id: 'four', name: 'Four', placement: null, capabilities: [] }
			]
		};
		const used: Used[] = [
			{ device: 'tv', joules: [10, 20] },
			{ device: 'box', joules: [10, 0] },
			{ device: 'four', joules: [0, 50] },
			{ device: 'ancien', joules: [10, 0] },
			{ device: 'prise', joules: [0, 0] }
		];
		expect([total(used), totals(used, 2)]).toEqual([100, [30, 70]]);
		const names = (by: 'device' | 'room') =>
			sharesOf(used, home, by).map(({ name, percent }) => [name, percent]);
		expect(names('device')).toEqual([
			['Four', 50],
			['Télé', 30],
			['Box', 10],
			['Appareil retiré', 10]
		]);
		expect(names('room')).toEqual([
			['Sans pièce', 60],
			['Salon', 40]
		]);
	});
});
