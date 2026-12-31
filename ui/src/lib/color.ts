import { t } from './i18n';
import type { Color } from './model';

/** Les couleurs à choisir par leur nom, dans une scène ou une automatisation. */
export const COLORS: { name: string; color: Color }[] = [
	{ name: t('Rouge'), color: { hue: 0, saturation: 100 } },
	{ name: t('Orange'), color: { hue: 30, saturation: 100 } },
	{ name: t('Jaune'), color: { hue: 55, saturation: 100 } },
	{ name: t('Vert'), color: { hue: 120, saturation: 100 } },
	{ name: t('Turquoise'), color: { hue: 175, saturation: 100 } },
	{ name: t('Bleu'), color: { hue: 235, saturation: 100 } },
	{ name: t('Violet'), color: { hue: 280, saturation: 100 } },
	{ name: t('Rose'), color: { hue: 325, saturation: 100 } },
	{ name: t('Blanc'), color: { hue: 0, saturation: 0 } }
];

/** En dessous, l'œil voit du blanc. */
const PALE = 10;

const distance = (one: number, other: number) => {
	const gap = Math.abs(one - other);
	return Math.min(gap, 360 - gap);
};

/** Le nom de la couleur la plus proche. */
export function colorName({ hue, saturation }: Color): string {
	if (saturation < PALE) return t('Blanc');
	return COLORS.slice(0, -1).reduce((best, one) =>
		distance(one.color.hue, hue) < distance(best.color.hue, hue) ? one : best
	).name;
}

/** Reconnaît une couleur exacte. */
export const colorKey = ({ hue, saturation }: Color): string => `${hue}:${saturation}`;
