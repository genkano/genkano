import { bound } from './room';
import type { LiveHome } from './live';
import type { Used } from './model';

export type Span = 'day' | 'week' | 'month' | 'year';

export const SPANS: { value: Span; name: string }[] = [
	{ value: 'day', name: 'Jour' },
	{ value: 'week', name: 'Semaine' },
	{ value: 'month', name: 'Mois' },
	{ value: 'year', name: 'Année' }
];

const HOUR = 60 * 60 * 1000;

/** Une durée et ses barres : une par heure, par jour ou par mois. */
export interface Stretch {
	/** Le début de chaque barre, puis la fin de la dernière. */
	edges: Date[];
	name: string;
}

/** Le début d'une durée, `back` durées avant celle de maintenant. */
function startOf(span: Span, now: Date, back: number): Date {
	const [year, month, day] = [now.getFullYear(), now.getMonth(), now.getDate()];
	switch (span) {
		case 'day':
			return new Date(year, month, day - back);
		case 'week':
			// Une semaine commence le lundi.
			return new Date(year, month, day - ((now.getDay() + 6) % 7) - 7 * back);
		case 'month':
			return new Date(year, month - back);
		case 'year':
			return new Date(year - back, 0);
	}
}

const NAMED_DAY = new Intl.DateTimeFormat('fr', { weekday: 'long', day: 'numeric', month: 'long' });
const DATE = new Intl.DateTimeFormat('fr', { day: 'numeric', month: 'long' });
const MONTH = new Intl.DateTimeFormat('fr', { month: 'long', year: 'numeric' });
const ONLY_MONTH = new Intl.DateTimeFormat('fr', { month: 'long' });
const SHORT_DAY = new Intl.DateTimeFormat('fr', { weekday: 'short' });
const LETTER = new Intl.DateTimeFormat('fr', { month: 'narrow' });

const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

function nameOf(span: Span, start: Date, end: Date, back: number): string {
	switch (span) {
		case 'day':
			return ['Aujourd’hui', 'Hier'][back] ?? capital(NAMED_DAY.format(start));
		case 'week': {
			if (back < 2) return ['Cette semaine', 'La semaine dernière'][back];
			const last = new Date(end.getFullYear(), end.getMonth(), end.getDate() - 1);
			return capital(DATE.formatRange(start, last));
		}
		case 'month':
			return capital(MONTH.format(start));
		case 'year':
			return String(start.getFullYear());
	}
}

export function stretch(span: Span, now: Date, back: number): Stretch {
	const start = startOf(span, now, back);
	const end = startOf(span, now, back - 1);
	const edges = [start];
	for (let index = 1; ; index++) {
		const edge =
			span === 'day'
				? // Un jour de changement d'heure a 23 ou 25 heures.
					new Date(start.getTime() + index * HOUR)
				: span === 'year'
					? new Date(start.getFullYear(), index)
					: new Date(start.getFullYear(), start.getMonth(), start.getDate() + index);
		if (edge >= end) break;
		edges.push(edge);
	}
	edges.push(end);
	return { edges, name: nameOf(span, start, end, back) };
}

/**
 * La durée d'avant, arrêtée au même avancement si celle-ci n'est pas finie. Sa
 * première heure ou son premier jour est à part, pour savoir si elle a été
 * mesurée dès le début.
 */
export function before(span: Span, now: Date, back: number): Date[] {
	const start = startOf(span, now, back);
	const previous = startOf(span, now, back + 1);
	let end = start;
	if (back === 0) {
		// L'énergie est rangée par heure : l'heure en cours compte en entier.
		const elapsed = Math.ceil((now.getTime() - start.getTime()) / HOUR) * HOUR;
		end = new Date(Math.min(previous.getTime() + Math.max(elapsed, HOUR), start.getTime()));
	}
	const first = new Date(previous.getTime() + (span === 'day' ? HOUR : 24 * HOUR));
	return first < end ? [previous, first, end] : [previous, end];
}

export function addressOf(edges: Date[]): string {
	return `energy?edges=${edges.map((edge) => edge.getTime() / 1000).join()}`;
}

/** Le repère sous une barre, ou `undefined` s'il n'y a pas la place. */
export function markOf(span: Span, edge: Date): string | undefined {
	switch (span) {
		case 'day':
			return edge.getHours() % 6 === 0 ? `${edge.getHours()} h` : undefined;
		case 'week':
			return SHORT_DAY.format(edge);
		case 'month':
			return edge.getDate() % 5 === 1 && edge.getDate() < 31 ? String(edge.getDate()) : undefined;
		case 'year':
			return LETTER.format(edge);
	}
}

/** Une barre en quelques mots, par exemple « de 8 h à 9 h ». */
export function barName(span: Span, start: Date, end: Date): string {
	if (span === 'day') return `De ${start.getHours()} h à ${end.getHours()} h`;
	return capital((span === 'year' ? ONLY_MONTH : NAMED_DAY).format(start));
}

const WATT_HOUR = 3600;
const whole = new Intl.NumberFormat('fr', { maximumFractionDigits: 0 });
const tenths = new Intl.NumberFormat('fr', { maximumFractionDigits: 1 });

/** Une énergie avec trois chiffres au plus d'utiles, par exemple « 8,2 kWh ». */
export function energy(joules: number): string {
	const hours = joules / WATT_HOUR;
	if (hours < 999.5) return `${whole.format(hours)}\u00a0Wh`;
	return `${(hours < 99_950 ? tenths : whole).format(hours / 1000)}\u00a0kWh`;
}

export const power = (watts: number) => `${whole.format(watts)}\u00a0W`;

const sum = (values: number[]) => values.reduce((total, value) => total + value, 0);

/** L'énergie de toute la maison, barre par barre. */
export function totals(used: Used[], count: number): number[] {
	return Array.from({ length: count }, (_, index) =>
		sum(used.map(({ joules }) => joules[index] ?? 0))
	);
}

export const total = (used: Used[]) => sum(used.flatMap(({ joules }) => joules));

/** L'écart avec la durée d'avant, ou `undefined` si elle n'a pas été mesurée dès le début. */
export function comparison(span: Span, back: number, now: number, previous: Used[]) {
	const then = total(previous);
	if (totals(previous, 1)[0] <= 0) return undefined;
	const change = Math.round((now / then - 1) * 100);
	const than = {
		day: back === 0 ? 'qu’hier à la même heure' : 'que la veille',
		week: back === 0 ? 'que la semaine dernière au même moment' : 'que la semaine d’avant',
		month: back === 0 ? 'que le mois dernier au même moment' : 'que le mois d’avant',
		year: back === 0 ? 'que l’an dernier au même moment' : 'que l’année d’avant'
	}[span];
	if (change === 0) return `Autant ${than}`;
	return bound(`${Math.abs(change)} % de ${change > 0 ? 'plus' : 'moins'} ${than}`);
}

export interface Share {
	key: string;
	name: string;
	/** La pièce de l'appareil. */
	detail?: string;
	joules: number;
	/** La part du total, en pour cent. */
	percent: number;
}

/** Ce qui consomme, du plus gourmand au plus sobre. */
export function sharesOf(
	used: Used[],
	{ floors, devices }: LiveHome['home'],
	by: 'device' | 'room'
): Share[] {
	const rooms = new Map(floors.flatMap((floor) => floor.rooms).map(({ id, name }) => [id, name]));
	const all = total(used);
	const shares = new Map<string, Share>();
	for (const { device: id, joules } of used) {
		const device = devices.find((device) => device.id === id);
		const place = device?.placement?.room;
		const room = place === undefined ? undefined : rooms.get(place);
		const share: Omit<Share, 'joules' | 'percent'> =
			by === 'device'
				? // Un appareil retiré garde son énergie passée.
					{ key: id, name: device?.name ?? 'Appareil retiré', detail: room }
				: { key: room ? `room ${place}` : 'none', name: room ?? 'Sans pièce' };
		const known = shares.get(share.key) ?? { ...share, joules: 0, percent: 0 };
		known.joules += sum(joules);
		known.percent = all > 0 ? (known.joules / all) * 100 : 0;
		shares.set(share.key, known);
	}
	return [...shares.values()]
		.filter(({ joules }) => joules > 0)
		.sort((a, b) => b.joules - a.joules);
}
