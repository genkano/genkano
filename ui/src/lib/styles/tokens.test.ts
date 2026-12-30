import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { MIN_LIGHT_SHARE } from '../lighting';
import { LIGHTS, linearRgb, ORIGINAL, styleOf, type Rgb } from '../theme';
import type { Theme } from '../model';

const css = readFileSync(new URL('./tokens.css', import.meta.url), 'utf8');

type Lch = [number, number, number];

/** Une couleur « #rrggbb » en clarté, intensité et teinte OKLCH. */
function parse(hex: string): Lch {
	const [r, g, b] = [1, 3, 5].map((start) => {
		const c = parseInt(hex.slice(start, start + 2), 16) / 255;
		return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
	});
	const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
	const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
	const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
	const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
	const d = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
	const hue = ((Math.atan2(d, a) * 180) / Math.PI + 360) % 360;
	return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, Math.hypot(a, d), hue];
}

/** La couleur écrite et les réglages du thème qu'elle suit. */
interface Token {
	colors: Lch[];
	vivid?: string;
	turn?: string;
}

function read(name: string): Token {
	const value = css.match(new RegExp(`--${name}: ([^;]+);`))?.[1] ?? '';
	const colors = (value.match(/#[0-9a-f]{6}/g) ?? []).map(parse);
	if (colors.length === 0) throw new Error(`Couleur introuvable : ${name}`);
	const [vivid, turn] = [/c \* var\(--([a-z-]+)\)/, /h \+ var\(--([a-z-]+)\)/].map(
		(rule) => value.match(rule)?.[1]
	);
	return { colors, vivid, turn };
}

const NAMES = [
	...['ground', 'paper', 'ink', 'floor', 'on-floor', 'light', 'on-light', 'glow', 'lamp-off'],
	...['lamp-on', 'panel', 'on-panel', 'on-panel-quiet', 'track', 'alarm', 'on-alarm'],
	...['rest', 'on-rest']
];
const tokens = new Map(NAMES.map((name) => [name, read(name)]));

/** Les couleurs d'un thème, telles que l'écran les montre. */
function painter(theme: Theme, night: number) {
	const settings = new Map(
		styleOf(theme)
			.split('; ')
			.map((line) => [line.slice(2).split(': ')[0], Number(line.split(': ')[1])])
	);
	return (name: string): Rgb => {
		const { colors, vivid, turn } = tokens.get(name) as Token;
		const [lightness, chroma, hue] = colors[night] ?? colors[0];
		const shown = linearRgb(
			lightness,
			chroma * (vivid ? (settings.get(vivid) as number) : 1),
			hue + (turn ? (settings.get(turn) as number) : 0)
		);
		return shown.map((c) => Math.min(1, Math.max(0, c))) as Rgb;
	};
}

const curve = (c: number) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);
const straight = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);

/** Mélange comme `color-mix(in srgb, …)`. */
function mix(a: Rgb, b: Rgb, share: number): Rgb {
	return a.map((c, i) => straight(curve(c) + (curve(b[i]) - curve(c)) * share)) as Rgb;
}

const luminance = ([r, g, b]: Rgb) => 0.2126 * r + 0.7152 * g + 0.0722 * b;

function contrast(a: Rgb, b: Rgb): number {
	const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
	return (high + 0.05) / (low + 0.05);
}

const PAIRS: [string, string, number][] = [
	['ink', 'ground', 4.5],
	['ink', 'paper', 4.5],
	['on-floor', 'floor', 4.5],
	['on-light', 'light', 4.5],
	['on-light', 'glow', 4.5],
	['on-light', 'lamp-on', 4.5],
	['on-panel', 'panel', 4.5],
	['on-panel-quiet', 'panel', 4.5],
	['on-panel', 'on-light', 4.5],
	['on-alarm', 'alarm', 4.5],
	['on-rest', 'rest', 4.5],
	['on-floor', 'lamp-off', 3],
	['light', 'panel', 3],
	['light', 'track', 3]
];

/** Tous les 10 degrés de teinte et de lumière, à cinq intensités. */
const THEMES: Theme[] = [ORIGINAL];
for (let hue = 0; hue < 360; hue += 10) {
	for (let light = 40; light <= 140; light += 10) {
		for (const vividness of [0, 25, 50, 75, 100]) {
			THEMES.push({ ...ORIGINAL, hue, light, vividness });
		}
	}
}

describe.each([
	['jour', 0],
	['nuit', 1]
])('contrastes de tous les thèmes, %s', (_, night) => {
	/** Le thème le plus défavorable, pour que l'échec le nomme. */
	function worst(measure: (color: (name: string) => Rgb) => number) {
		return THEMES.map((theme) => ({ theme, value: measure(painter(theme, night)) })).reduce(
			(low, next) => (next.value < low.value ? next : low)
		);
	}

	it.each(PAIRS)('%s se lit sur %s', (text, background, least) => {
		const { theme, value } = worst((color) => contrast(color(text), color(background)));
		expect(value, JSON.stringify(theme)).toBeGreaterThanOrEqual(least);
	});

	it('une barre de consommation se voit sur une carte', () => {
		// « --used » suit « --action » : foncée le jour, lumineuse la nuit.
		const used = night ? 'light' : 'on-light';
		const { theme, value } = worst((color) => contrast(color(used), color('paper')));
		expect(value, JSON.stringify(theme)).toBeGreaterThanOrEqual(3);
	});

	it('le nom d’une pièce à peine éclairée se lit', () => {
		const { theme, value } = worst((color) =>
			contrast(color('on-light'), mix(color('floor'), color('light'), MIN_LIGHT_SHARE / 100))
		);
		expect(value, JSON.stringify(theme)).toBeGreaterThanOrEqual(4.5);
	});

	it('la clarté connue de la lumière est celle de la feuille de style', () => {
		const written = tokens.get('light')?.colors[night] as Lch;
		LIGHTS[night].forEach((value, i) => expect(value).toBeCloseTo(written[i], i === 2 ? 0 : 2));
	});
});
