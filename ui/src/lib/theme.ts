import { t } from './i18n';
import type { Corners, Theme } from './model';

/** Le thème d'origine, celui des couleurs écrites dans tokens.css. */
export const ORIGINAL: Theme = { hue: 285, vividness: 100, light: 90, corners: 'soft' };

/** Des thèmes prêts à l'emploi, pour partir d'une bonne base. */
export const PRESETS: { name: string; theme: Theme }[] = [
	{ name: t('Lilas'), theme: ORIGINAL },
	{ name: t('Océan'), theme: { hue: 235, vividness: 85, light: 90, corners: 'round' } },
	{ name: t('Forêt'), theme: { hue: 155, vividness: 60, light: 100, corners: 'soft' } },
	{ name: t('Argile'), theme: { hue: 35, vividness: 60, light: 80, corners: 'soft' } },
	{ name: t('Prune'), theme: { hue: 345, vividness: 75, light: 75, corners: 'round' } },
	{ name: t('Graphite'), theme: { hue: 260, vividness: 12, light: 90, corners: 'square' } }
];

export const CORNERS: { value: Corners; name: string }[] = [
	{ value: 'square', name: t('Droits') },
	{ value: 'soft', name: t('Adoucis') },
	{ value: 'round', name: t('Ronds') }
];

export type Rgb = [number, number, number];

/** Une couleur OKLCH en rouge, vert et bleu linéaires, hors de 0 à 1 si l'écran ne peut la montrer. */
export function linearRgb(lightness: number, chroma: number, hue: number): Rgb {
	const angle = (hue * Math.PI) / 180;
	const [a, b] = [chroma * Math.cos(angle), chroma * Math.sin(angle)];
	const l = (lightness + 0.3963377774 * a + 0.2158037573 * b) ** 3;
	const m = (lightness - 0.1055613458 * a - 0.0638541728 * b) ** 3;
	const s = (lightness - 0.0894841775 * a - 1.291485548 * b) ** 3;
	return [
		4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
		-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
		-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s
	];
}

/** La lumière de tokens.css, de jour puis de nuit : clarté, intensité et teinte. */
export const LIGHTS = [
	[0.894, 0.134, 89.8],
	[0.856, 0.136, 86.2]
];

/**
 * L'intensité de la lumière, de 0 à 1. Un écran montre un jaune plus vif qu'un
 * orange de même clarté : au-delà, il assombrirait la couleur et le texte se lirait mal.
 */
function lightVivid(turn: number): number {
	const shown = (vivid: number) =>
		LIGHTS.every(([lightness, chroma, hue]) =>
			linearRgb(lightness, chroma * vivid, hue + turn).every((c) => c > -0.002 && c < 1.002)
		);
	let percent = 100;
	while (percent > 0 && !shown(percent / 100)) percent--;
	return percent / 100;
}

/** Les réglages d'un thème pour tokens.css, à poser sur un élément. */
export function styleOf({ hue, vividness, light }: Theme): string {
	const turn = light - ORIGINAL.light;
	return [
		`--turn: ${hue - ORIGINAL.hue}`,
		`--vivid: ${vividness / 100}`,
		`--light-turn: ${turn}`,
		`--light-vivid: ${lightVivid(turn)}`
	].join('; ');
}

/** Le nom courant d'une teinte. */
export function hueName(hue: number): string {
	return HUES.find(([end]) => hue < end)?.[1] ?? t('Rose');
}

const HUES: [number, string][] = [
	[15, t('Rose')],
	[40, t('Rouge')],
	[75, t('Orange')],
	[115, t('Jaune')],
	[165, t('Vert')],
	[215, t('Turquoise')],
	[270, t('Bleu')],
	[320, t('Violet')],
	[360, t('Rose')]
];

/** Le nom d'une couleur de lumière. */
export function lightName(light: number): string {
	if (light < 60) return t('Pêche');
	if (light < 80) return t('Ambre');
	return light < 105 ? t('Or') : t('Tilleul');
}

export function same(a: Theme, b: Theme): boolean {
	return (
		a.hue === b.hue && a.vividness === b.vividness && a.light === b.light && a.corners === b.corners
	);
}

/** Applique un thème à la page. `keep` le garde pour la prochaine ouverture (voir app.html). */
export function paint(theme: Theme, keep: boolean) {
	const root = document.documentElement;
	const style = styleOf(theme);
	root.setAttribute('style', style);
	root.dataset.corners = theme.corners;
	if (keep) remember('look', JSON.stringify({ style, corners: theme.corners }));
}

/** Le jour ou la nuit, un choix propre à cet écran. */
export type Scheme = 'auto' | 'light' | 'dark';

export const SCHEMES: { value: Scheme; name: string }[] = [
	{ value: 'auto', name: t('Comme l’appareil') },
	{ value: 'light', name: t('Jour') },
	{ value: 'dark', name: t('Nuit') }
];

export function currentScheme(): Scheme {
	const known = document.documentElement.dataset.scheme;
	return SCHEMES.find(({ value }) => value === known)?.value ?? 'auto';
}

export function chooseScheme(scheme: Scheme) {
	document.documentElement.dataset.scheme = scheme;
	remember('scheme', scheme);
}

/** Garde un réglage de cet écran. */
export function remember(key: string, value: string) {
	try {
		localStorage.setItem(key, value);
	} catch {
		// Une navigation privée peut refuser : l'écran l'oubliera à la fermeture.
	}
}
