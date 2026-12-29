import { describe, expect, it } from 'vitest';
import { hueName, LIGHTS, lightName, linearRgb, ORIGINAL, PRESETS, same, styleOf } from './theme';
import { apply, emptyHome } from './live';

describe('thème', () => {
	it('le thème d’origine ne change aucune couleur', () => {
		expect(styleOf(ORIGINAL)).toBe('--turn: 0; --vivid: 1; --light-turn: 0; --light-vivid: 1');
	});

	it('la lumière reste dans ce qu’un écran peut montrer', () => {
		for (let light = 40; light <= 140; light++) {
			const vivid = Number(/--light-vivid: ([\d.]+)/.exec(styleOf({ ...ORIGINAL, light }))?.[1]);
			expect(vivid).toBeGreaterThan(0.4);
			for (const [lightness, chroma, hue] of LIGHTS) {
				const channels = linearRgb(lightness, chroma * vivid, hue + light - 90);
				expect(Math.min(...channels)).toBeGreaterThan(-0.002);
				expect(Math.max(...channels)).toBeLessThan(1.002);
			}
		}
	});

	it('les teintes ont un nom', () => {
		expect([0, 30, 155, 250, 285, 359].map(hueName)).toEqual([
			'Rose',
			'Rouge',
			'Vert',
			'Bleu',
			'Violet',
			'Rose'
		]);
		expect([40, 70, 90, 140].map(lightName)).toEqual(['Pêche', 'Ambre', 'Or', 'Tilleul']);
	});

	it('chaque thème proposé est différent', () => {
		for (const [i, a] of PRESETS.entries()) {
			expect(PRESETS.findIndex((b) => same(a.theme, b.theme))).toBe(i);
		}
	});

	it('suit le thème choisi sur un autre écran', () => {
		const live = emptyHome();
		apply(live, { type: 'theme', theme: PRESETS[2].theme });
		expect(live.theme).toEqual(PRESETS[2].theme);
	});
});
