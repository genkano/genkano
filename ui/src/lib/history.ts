import { HOUR, LOCALE, t } from './i18n';
import { amount } from './format';
import type { Curve, Device, MeasureCapability, Period, Unit } from './model';

/** Une mesure d'un appareil dont on peut montrer la courbe. */
export interface Measure {
	key: string;
	device: string;
	capability: MeasureCapability;
	label: string;
}

const NAMES: Record<MeasureCapability, string> = {
	temperature: t('Température'),
	humidity: t('Humidité'),
	consumption: t('Consommation')
};

/** L'écart le plus petit montré, pour qu'un frémissement ne ressemble pas à une montagne. */
const SMALLEST_SPAN: Record<Unit, number> = {
	temperature: 20,
	humidity: 10,
	power: 10,
	energy: 100 * 3600
};

/** Les courbes d'une pièce. La première est celle du capteur de climat. */
export function measuresOf(devices: Device[]): Measure[] {
	const capabilities = Object.keys(NAMES) as MeasureCapability[];
	return capabilities.flatMap((capability) =>
		devices
			.filter((device) => device.capabilities.includes(capability))
			// Un radiateur mesure sa propre chaleur : il passe après un vrai capteur.
			.sort((a, b) => climate(b) - climate(a))
			.map(({ id, name }) => ({
				key: `${capability} ${id}`,
				device: id,
				capability,
				label: `${NAMES[capability]}, ${name}`
			}))
	);
}

function climate({ capabilities }: Device): number {
	return Number(capabilities.includes('humidity'));
}

/** Des graduations rondes qui couvrent toutes les valeurs, de bas en haut. */
export function valueTicks({ points }: Pick<Curve, 'points'>, unit: Unit): number[] {
	const low = Math.min(...points.map(([, low]) => low));
	const high = Math.max(...points.map(([, , , high]) => high));
	return ticksOf(low, high, unit);
}

/** Les graduations qui couvrent ces deux valeurs. */
export function ticksOf(low: number, high: number, unit: Unit): number[] {
	// Une puissance ou une énergie se lit depuis zéro.
	const fromZero = unit === 'power' || unit === 'energy';
	if (fromZero) low = Math.min(low, 0);
	const missing = SMALLEST_SPAN[unit] - (high - low);
	if (missing > 0) {
		if (!fromZero) low -= missing / 2;
		high = low + SMALLEST_SPAN[unit];
	}
	// Une énergie se compte en joules et se lit en watts-heures.
	const grain = unit === 'energy' ? 3600 : 1;
	return roundTicks(low / grain, high / grain).map((tick) => tick * grain);
}

/** Une échelle par unité : à hauteur égale, valeur égale. */
export function commonTicks(curves: ({ unit: Unit } & Pick<Curve, 'points'>)[]) {
	const ticks: Partial<Record<Unit, number[]>> = {};
	for (const { unit } of curves) {
		const points = curves.filter((curve) => curve.unit === unit).flatMap(({ points }) => points);
		if (points.length > 0) ticks[unit] ??= valueTicks({ points }, unit);
	}
	return ticks;
}

/** Environ quatre graduations rondes, d'au moins `low` à au moins `high`. */
function roundTicks(low: number, high: number): number[] {
	const rough = (high - low) / 4;
	const power = 10 ** Math.floor(Math.log10(rough));
	const step = [1, 2, 5, 10].map((n) => n * power).find((step) => step >= rough) ?? rough;
	const first = Math.floor(low / step);
	const last = Math.ceil(high / step);
	return Array.from({ length: last - first + 1 }, (_, index) => (first + index) * step);
}

const HOURS = new Intl.DateTimeFormat(LOCALE, { hour: HOUR, minute: '2-digit' });
const WEEKDAY = new Intl.DateTimeFormat(LOCALE, { weekday: 'short' });
const DATE = new Intl.DateTimeFormat(LOCALE, { day: 'numeric', month: 'short' });
const MOMENT = new Intl.DateTimeFormat(LOCALE, {
	weekday: 'short',
	day: 'numeric',
	month: 'short',
	hour: HOUR,
	minute: '2-digit'
});

const DAY_S = 24 * 3600;

/** La façon d'écrire les moments d'une courbe, selon sa longueur. */
export function periodOf({ start_s, end_s }: Curve): Period {
	const days = (end_s - start_s) / DAY_S;
	return days < 2 ? 'day' : days < 10 ? 'week' : 'month';
}

/** Les repères de temps, à l'heure de la maison : toutes les 6 heures, chaque jour ou tous les 5 jours. */
export function timeTicks(curve: Curve) {
	const { start_s, end_s } = curve;
	const period = periodOf(curve);
	const ticks: { at_s: number; label: string }[] = [];
	const at = new Date(start_s * 1000);
	at.setMinutes(0, 0, 0);
	if (period === 'day') at.setHours(Math.floor(at.getHours() / 6) * 6);
	else at.setHours(0);
	const format = { day: HOURS, week: WEEKDAY, month: DATE }[period];
	while (at.getTime() <= end_s * 1000) {
		const at_s = at.getTime() / 1000;
		if (at_s >= start_s) ticks.push({ at_s, label: format.format(at) });
		// Par l'heure locale, un changement d'heure ne décale pas les repères.
		if (period === 'day') at.setHours(at.getHours() + 6);
		else at.setDate(at.getDate() + (period === 'week' ? 1 : 5));
	}
	return ticks;
}

export function momentOf(at_s: number, period: Period): string {
	return (period === 'day' ? HOURS : MOMENT).format(at_s * 1000);
}

/** Les suites de points sans trou. Relier deux suites inventerait des mesures. */
export function runs({ points, step_s }: Curve): Curve['points'][] {
	const runs: Curve['points'][] = [];
	let previous = -Infinity;
	for (const point of points) {
		if (point[0] - previous > step_s) runs.push([]);
		runs.at(-1)?.push(point);
		previous = point[0];
	}
	return runs;
}

/** La courbe en une phrase. */
export function summarize({ points }: Curve, unit: Unit): string {
	const low = Math.min(...points.map(([, low]) => low));
	const high = Math.max(...points.map(([, , , high]) => high));
	const mean = Math.round(points.reduce((sum, [, , mean]) => sum + mean, 0) / points.length);
	const [from, to, middle] = [low, high, mean].map((value) => amount(unit, value));
	return t('De {from} à {to}, {middle} en moyenne', { from, to, middle });
}
