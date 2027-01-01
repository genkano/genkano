import { HOUR, LOCALE } from './i18n';
import type { LogLine, LogService } from './model';

/** Autant que le serveur en garde. */
const KEPT = 1000;

/** Un journal, ou dans celui de Genkano, les messages d'une seule extension. */
export interface LogSource {
	service: LogService;
	extension: string | null;
}

/** Une source dans une adresse ou une liste : `zigbee`, ou `home/hilo`. */
export function sourceOf(text: string): LogSource {
	const [service, extension] = text.split('/');
	return { service: service as LogService, extension: extension || null };
}

export const logAddress = (source: string) => `/journaux/?source=${encodeURIComponent(source)}`;

/** Le moment à partir duquel demander la suite. */
export const lastMoment = (lines: LogLine[]) => lines.at(-1)?.at_ms ?? 0;

/**
 * Ajoute la suite d'un journal. Elle répète les messages écrits au moment demandé
 * ou après, coupés ici comme sur le serveur.
 */
export function continued(known: LogLine[], since: number, next: LogLine[]): LogLine[] {
	const end = known.findIndex(({ at_ms }) => at_ms >= since);
	const kept = end < 0 ? known : known.slice(0, end);
	if (next.length === known.length - kept.length) return known;
	return [...kept, ...next].slice(-KEPT);
}

/** Sans accents ni majuscules : « Détecteur » se trouve avec « detec ». */
const folded = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

export interface Wanted {
	extension: string | null;
	problems: boolean;
	search: string;
}

export function matching(lines: LogLine[], { extension, problems, search }: Wanted): LogLine[] {
	const words = folded(search).split(/\s+/).filter(Boolean);
	return lines.filter((line) => {
		if (extension && line.extension !== extension) return false;
		if (problems && line.level !== 'warning' && line.level !== 'error') return false;
		if (words.length === 0) return true;
		const text = folded(`${line.extension ?? ''} ${line.text}`);
		return words.every((word) => text.includes(word));
	});
}

/** Les messages de chaque jour, dans l'ordre du journal. */
export function byDay(lines: LogLine[]): { day: string; lines: LogLine[] }[] {
	const days: { day: string; lines: LogLine[] }[] = [];
	for (const line of lines) {
		const day = date.format(line.at_ms);
		const last = days.at(-1);
		if (last?.day === day) last.lines.push(line);
		else days.push({ day, lines: [line] });
	}
	return days;
}

const date = new Intl.DateTimeFormat(LOCALE, { weekday: 'long', day: 'numeric', month: 'long' });
const time = new Intl.DateTimeFormat(LOCALE, {
	hour: HOUR,
	minute: '2-digit',
	second: '2-digit'
});

export const second = (at_ms: number) => time.format(at_ms);

/** Les messages en texte simple, pour les coller ailleurs. */
export function asText(lines: LogLine[]): string {
	return lines
		.map(({ at_ms, level, extension, text }) => {
			const at = new Date(at_ms - new Date(at_ms).getTimezoneOffset() * 60_000);
			const moment = at.toISOString().slice(0, 19).replace('T', ' ');
			return `${moment} ${level} ${extension ? `${extension}: ` : ''}${text}`;
		})
		.join('\n');
}
