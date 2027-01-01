import { describe, expect, it } from 'vitest';
import { fromInches, inchesOf, parseLengths, written, writtenSurface } from './length';

describe('les longueurs', () => {
	it('s’écrivent en mètres ou en pieds et pouces', () => {
		expect(written(350, 'metric')).toBe('3,5\u00a0m');
		expect(written(356, 'metric')).toBe('3,56\u00a0m');
		expect(written(381, 'imperial')).toBe('12′\u00a06″');
		// Jamais « 11′ 12″ ».
		expect(written(365, 'imperial')).toBe('12′\u00a00″');
		expect(writtenSurface(160_000, 'imperial')).toBe('172\u00a0pi²');
	});

	it('gardent chaque pouce, même arrondies au centimètre', () => {
		for (let inches = 0; inches < 4000; inches += 1) {
			if (inchesOf(fromInches(inches)) !== inches) throw new Error(`${inches} pouces`);
		}
		expect(fromInches(150)).toBe(381);
	});

	it('restent métriques sans choix connu', () => {
		expect([null, 'coudées', 'imperial'].map(parseLengths)).toEqual([
			'metric',
			'metric',
			'imperial'
		]);
	});
});
