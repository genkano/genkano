import { describe, expect, it } from 'vitest';
import { DEFAULT, fitTogether, parseWall, restingPlace, untilNextMinute } from './wall';

describe('le réglage gardé par une tablette', () => {
	it('se relit tel quel', () => {
		const settings = { on: true, board: 3, rest: 0 };
		expect(parseWall(JSON.stringify(settings))).toEqual(settings);
	});

	it.each([null, '', 'null', '[]', '{abîmé', '{"on":"oui","board":"3","rest":7}', '{"rest":-1}'])(
		'reprend l’origine pour %s',
		(text) => expect(parseWall(text)).toEqual(DEFAULT)
	);
});

describe('l’horloge', () => {
	it('attend le début de la minute suivante', () => {
		expect(untilNextMinute(60_000)).toBe(60_000);
		expect(untilNextMinute(119_999)).toBe(1);
	});

	it('bouge à chaque minute et reste dans l’écran', () => {
		const places = Array.from({ length: 17 * 11 }, (_, minute) => restingPlace(minute * 60_000));
		for (const { x, y } of places) {
			expect(Math.min(x, y)).toBeGreaterThanOrEqual(0);
			expect(Math.max(x, y)).toBeLessThanOrEqual(1);
		}
		for (let i = 1; i < places.length; i++) expect(places[i]).not.toEqual(places[i - 1]);
		expect(new Set(places.map(({ x }) => x.toFixed(3))).size).toBeGreaterThan(8);
	});
});

describe('les étages côte à côte', () => {
	const tablet = { width: 936, height: 720, gap: 24 };

	it('restent ensemble quand ils sont étroits', () => {
		expect(fitTogether(tablet, [1000 / 1400, 1000 / 1400])).toBe(true);
	});

	it('se montrent un par un quand ils deviendraient petits', () => {
		expect(fitTogether(tablet, [1.4, 1.4])).toBe(false);
		expect(fitTogether({ width: 752, height: 860, gap: 24 }, [1000 / 1400, 1000 / 1400])).toBe(
			false
		);
		expect(fitTogether({ width: 640, height: 450, gap: 24 }, [0.7, 0.7])).toBe(false);
		expect(fitTogether(tablet, [0.7, 0.7, 0.7])).toBe(false);
	});

	it('n’ont pas de choix à faire pour un seul étage, ni avant la mesure', () => {
		expect(fitTogether(tablet, [1.4])).toBe(true);
		expect(fitTogether({ width: 0, height: 0, gap: 24 }, [0.7, 0.7])).toBe(false);
	});
});
