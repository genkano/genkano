import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { MIN_LIGHT_SHARE } from '../lighting';

const css = readFileSync(new URL('./tokens.css', import.meta.url), 'utf8');

type Rgb = number[];

function parse(hex: string): Rgb {
	return [1, 3, 5].map((start) => parseInt(hex.slice(start, start + 2), 16));
}

function token(name: string, theme: number): Rgb {
	const value = css.match(new RegExp(`--${name}: ([^;]+);`))?.[1] ?? '';
	const colors = value.match(/#[0-9a-f]{6}/g) ?? [];
	const color = colors[theme] ?? colors[0];
	if (!color) throw new Error(`Couleur introuvable : ${name}`);
	return parse(color);
}

function mix(a: Rgb, b: Rgb, share: number): Rgb {
	return a.map((channel, i) => channel + (b[i] - channel) * share);
}

function luminance(color: Rgb): number {
	const [r, g, b] = color.map((channel) => {
		const c = channel / 255;
		return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
	});
	return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: Rgb, b: Rgb): number {
	const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
	return (high + 0.05) / (low + 0.05);
}

describe.each([
	['jour', 0],
	['nuit', 1]
])('contrastes, %s', (_, theme) => {
	it.each([
		['ink', 'ground'],
		['ink', 'paper'],
		['on-floor', 'floor'],
		['on-light', 'light'],
		['on-light', 'glow'],
		['on-light', 'lamp-on'],
		['on-panel', 'panel'],
		['on-panel-quiet', 'panel'],
		['on-action', 'action']
	])('le texte %s se lit sur %s', (text, background) => {
		expect(contrast(token(text, theme), token(background, theme))).toBeGreaterThanOrEqual(4.5);
	});

	it('le nom d’une pièce à peine éclairée se lit', () => {
		const dimmest = mix(token('floor', theme), token('light', theme), MIN_LIGHT_SHARE / 100);
		expect(contrast(token('on-light', theme), dimmest)).toBeGreaterThanOrEqual(4.5);
	});

	it('l’icône d’une lampe éteinte se distingue', () => {
		expect(contrast(token('on-floor', theme), token('lamp-off', theme))).toBeGreaterThanOrEqual(3);
	});
});
