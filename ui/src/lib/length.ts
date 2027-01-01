import { LOCALE, t } from './i18n';

/** Comment cet écran écrit les longueurs. Le modèle compte toujours en centimètres. */
export type Lengths = 'metric' | 'imperial';

export const LENGTHS: { value: Lengths; name: string }[] = [
	{ value: 'metric', name: t('Mètres') },
	{ value: 'imperial', name: t('Pieds et pouces') }
];

const INCH = 2.54;
export const FOOT = 12;
/** Une verge : trois pieds. */
const YARD = 91.44;

interface Ruler {
	/** Pas d'un geste : 10 cm, ou 3 pouces. */
	grid: number;
	/** Entre deux points du fond du plan : un mètre, ou trois pieds. */
	dots: number;
	/** Les côtés essayés pour une nouvelle pièce, du plus grand au plus petit. */
	sides: number[];
	/** Les côtés du premier étage. */
	floor: { width: number; length: number };
}

export const RULERS: Record<Lengths, Ruler> = {
	metric: {
		grid: 10,
		dots: 100,
		sides: [400, 300, 200, 100, 50],
		floor: { width: 1000, length: 1200 }
	},
	// 12, 9, 6, 3 et 2 pieds, dans un étage de 30 pieds sur 40.
	imperial: {
		grid: 3 * INCH,
		dots: YARD,
		sides: [366, 274, 183, 91, 61],
		floor: { width: 914, length: 1219 }
	}
};

/** En pouces entiers. Un pouce arrondi au centimètre se relit toujours juste. */
export const inchesOf = (centimetres: number) => Math.round(centimetres / INCH);
export const fromInches = (inches: number) => Math.round(inches * INCH);

/** « 3,5 m », ou « 11′ 6″ ». */
export function written(centimetres: number, lengths: Lengths): string {
	if (lengths === 'imperial') {
		const inches = inchesOf(centimetres);
		return `${Math.floor(inches / FOOT)}′\u00a0${inches % FOOT}″`;
	}
	const metres = (Math.round(centimetres) / 100).toLocaleString(LOCALE, {
		minimumFractionDigits: 1,
		maximumFractionDigits: 2
	});
	return `${metres}\u00a0m`;
}

/** « 62 m² », ou « 667 pi² ». */
export function writtenSurface(squareCentimetres: number, lengths: Lengths): string {
	const [size, unit] = lengths === 'imperial' ? [(FOOT * INCH) ** 2, t('pi²')] : [10_000, 'm²'];
	return `${Math.round(squareCentimetres / size).toLocaleString(LOCALE)}\u00a0${unit}`;
}

export const parseLengths = (known: string | null): Lengths =>
	known === 'imperial' ? 'imperial' : 'metric';
