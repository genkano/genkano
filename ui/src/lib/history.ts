import { amount } from './format';
import { numberOf, type LiveHome } from './live';
import type { Curve, Device, MeasureCapability, Period } from './model';

/** Une mesure d'un appareil dont on peut montrer la courbe. */
export interface Measure {
	key: string;
	device: string;
	capability: MeasureCapability;
	label: string;
}

const NAMES: Record<MeasureCapability, string> = {
	temperature: 'Température',
	humidity: 'Humidité',
	consumption: 'Consommation'
};

/** L'écart le plus petit montré, pour qu'un frémissement ne ressemble pas à une montagne. */
const SMALLEST_SPAN: Record<MeasureCapability, number> = {
	temperature: 20,
	humidity: 10,
	consumption: 10
};

/** Les mesures qui ont une courbe, dans l'ordre où elles se montrent. */
export const MEASURES = Object.entries(NAMES).map(([value, name]) => ({
	value: value as MeasureCapability,
	name
}));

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
export function valueTicks({ points }: Curve, capability: MeasureCapability): number[] {
	let low = Math.min(...points.map(([, low]) => low));
	let high = Math.max(...points.map(([, , , high]) => high));
	// Une puissance se lit depuis zéro.
	if (capability === 'consumption') low = Math.min(low, 0);
	const missing = SMALLEST_SPAN[capability] - (high - low);
	if (missing > 0) {
		if (capability !== 'consumption') low -= missing / 2;
		high = low + SMALLEST_SPAN[capability];
	}
	return roundTicks(low, high);
}

/** Une échelle commune : à hauteur égale, valeur égale. */
export function commonTicks(curves: Curve[], capability: MeasureCapability): number[] {
	const [first] = curves.filter(({ points }) => points.length > 0);
	if (!first) return [];
	return valueTicks({ ...first, points: curves.flatMap(({ points }) => points) }, capability);
}

/** Les courbes montrées d'abord : les plus gros consommateurs, ou les premiers capteurs. */
export function firstChoice(measures: Measure[], live: LiveHome): string[] {
	const power = ({ device, capability }: Measure) =>
		capability === 'consumption' ? (numberOf(live, device, capability) ?? 0) : 0;
	return [...measures]
		.sort((a, b) => power(b) - power(a))
		.slice(0, 4)
		.map(({ key }) => key);
}

/** Environ quatre graduations rondes, d'au moins `low` à au moins `high`. */
export function roundTicks(low: number, high: number): number[] {
	const rough = (high - low) / 4;
	const power = 10 ** Math.floor(Math.log10(rough));
	const step = [1, 2, 5, 10].map((n) => n * power).find((step) => step >= rough) ?? rough;
	const first = Math.floor(low / step);
	const last = Math.ceil(high / step);
	return Array.from({ length: last - first + 1 }, (_, index) => (first + index) * step);
}

const HOURS = new Intl.DateTimeFormat('fr', { hour: '2-digit', minute: '2-digit' });
const WEEKDAY = new Intl.DateTimeFormat('fr', { weekday: 'short' });
const DATE = new Intl.DateTimeFormat('fr', { day: 'numeric', month: 'short' });
const MOMENT = new Intl.DateTimeFormat('fr', {
	weekday: 'short',
	day: 'numeric',
	month: 'short',
	hour: '2-digit',
	minute: '2-digit'
});

/** Les repères de temps, à l'heure de la maison : toutes les 6 heures, chaque jour ou tous les 5 jours. */
export function timeTicks({ start_s, end_s }: Curve, period: Period) {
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
export function summarize({ points }: Curve, capability: MeasureCapability): string {
	const low = Math.min(...points.map(([, low]) => low));
	const high = Math.max(...points.map(([, , , high]) => high));
	const mean = Math.round(points.reduce((sum, [, , mean]) => sum + mean, 0) / points.length);
	const [from, to, middle] = [low, high, mean].map((value) => amount(capability, value));
	return `De ${from} à ${to}, ${middle} en moyenne`;
}
