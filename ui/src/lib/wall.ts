import { HOUR, LOCALE, t } from './i18n';
/** Ce qu'une tablette fixée au mur retient. Le réglage appartient à cet écran. */
export interface WallSettings {
	on: boolean;
	/** Le tableau montré à la place du plan. */
	board: number | null;
	/** Minutes sans geste avant le repos, ou 0 pour ne jamais s'y mettre. */
	rest: number;
}

export const RESTS = [
	{ value: '1', name: '1 min' },
	{ value: '5', name: '5 min' },
	{ value: '15', name: '15 min' },
	{ value: '0', name: t('Jamais') }
];

export const DEFAULT: WallSettings = { on: false, board: null, rest: 5 };

/** Relit le réglage gardé. Une valeur abîmée reprend sa valeur d'origine. */
export function parseWall(text: string | null): WallSettings {
	let known: Partial<Record<keyof WallSettings, unknown>> | null;
	try {
		known = JSON.parse(text ?? '{}');
	} catch {
		known = null;
	}
	const rest = known?.rest;
	const board = known?.board;
	return {
		on: known?.on === true,
		board: typeof board === 'number' && Number.isSafeInteger(board) ? board : DEFAULT.board,
		rest:
			typeof rest === 'number' && RESTS.some(({ value }) => value === String(rest))
				? rest
				: DEFAULT.rest
	};
}

/** Temps avant la prochaine minute, pour que l'horloge ne prenne pas de retard. */
export function untilNextMinute(now: number): number {
	return 60_000 - (now % 60_000);
}

/**
 * La place de l'horloge au repos, de 0 à 1 sur chaque axe. Elle change à chaque
 * minute, pour ne pas marquer l'écran.
 */
export function restingPlace(now: number): { x: number; y: number } {
	const minute = Math.floor(now / 60_000);
	// Deux périodes premières entre elles : tout l'écran sert avant une répétition.
	const swing = (period: number) => 1 - Math.abs(((minute % period) / period) * 2 - 1);
	return { x: swing(17), y: swing(11) };
}

/** L'heure et la date, comme on les lit au mur. */
export function clock(now: number): { time: string; date: string } {
	// « a.m. » et « p.m. » n'ont pas la place en grand.
	const time = TIME.formatToParts(now).filter(({ type }) => type !== 'dayPeriod');
	return {
		time: time
			.map(({ value }) => value)
			.join('')
			.trim(),
		date: DAY.format(now)
	};
}

const TIME = new Intl.DateTimeFormat(LOCALE, { hour: HOUR, minute: '2-digit' });
const DAY = new Intl.DateTimeFormat(LOCALE, { weekday: 'long', day: 'numeric', month: 'long' });

/** En dessous, les étages se montrent un par un plutôt que côte à côte. */
const LEAST_SHARE = 0.8;
/** Un étage moins haut n'aurait plus la place d'écrire dans ses petites pièces. */
const LEAST_HEIGHT = 560;

/**
 * Les étages tiennent côte à côte sans trop rapetisser par rapport à un étage seul.
 * `ratios` donne la largeur de chaque étage pour une hauteur de 1.
 */
export function fitTogether(
	{ width, height, gap }: { width: number; height: number; gap: number },
	ratios: number[]
): boolean {
	if (ratios.length < 2 || width <= 0 || height <= 0) return ratios.length === 1;
	const alone = Math.min(height, ...ratios.map((ratio) => width / ratio));
	const total = ratios.reduce((sum, ratio) => sum + ratio, 0);
	const together = Math.min(height, (width - gap * (ratios.length - 1)) / total);
	return together >= Math.max(alone * LEAST_SHARE, LEAST_HEIGHT);
}
