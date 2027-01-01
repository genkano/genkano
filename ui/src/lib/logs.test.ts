import { describe, expect, it } from 'vitest';
import { asText, byDay, continued, lastMoment, logAddress, matching, sourceOf } from './logs';
import type { LogLine } from './model';

const line = (at_ms: number, text: string, more: Partial<LogLine> = {}): LogLine => ({
	at_ms,
	level: 'info',
	extension: null,
	text,
	...more
});
const all = { extension: null, problems: false, search: '' };

describe('journaux', () => {
	it('désigne un service ou une extension', () => {
		expect(sourceOf('zigbee')).toEqual({ service: 'zigbee', extension: null });
		expect(sourceOf('home/hilo')).toEqual({ service: 'home', extension: 'hilo' });
		expect(logAddress('home/hilo')).toBe('/journaux/?source=home%2Fhilo');
	});

	it('ajoute la suite sans répéter un message', () => {
		const known = [line(1, 'a'), line(2, 'b'), line(2, 'c')];
		const next = [line(2, 'b'), line(2, 'c'), line(2, 'd'), line(3, 'e')];
		const texts = (lines: LogLine[]) => lines.map(({ text }) => text).join('');
		expect(texts(continued(known, lastMoment(known), next))).toBe('abcde');
		// Rien de nouveau : l'écran ne change pas, et une sélection reste en place.
		expect(continued(known, 2, next.slice(0, 2))).toBe(known);
		expect(texts(continued([], 0, next))).toBe('bcde');
	});

	it('suit une horloge qui recule', () => {
		const known = [line(5, 'a'), line(3, 'b')];
		const next = [line(5, 'a'), line(3, 'b'), line(4, 'c')];
		expect(continued(known, lastMoment(known), next)).toEqual(next);
	});

	it('ne garde que les derniers messages', () => {
		const known = Array.from({ length: 1000 }, (_, at) => line(at, 'x'));
		const after = continued(known, 999, [line(999, 'x'), line(1000, 'y')]);
		expect([after.length, after[0].at_ms, after.at(-1)?.text]).toEqual([1000, 1, 'y']);
	});

	it('filtre par extension, par gravité et par mots', () => {
		const lines = [
			line(1, 'Détecteur de fumée ajouté'),
			line(2, 'connexion fermée', { level: 'warning', extension: 'hilo' }),
			line(3, 'connexion ouverte', { extension: 'hilo' })
		];
		const moments = (wanted: Partial<typeof all> | { extension: string }) =>
			matching(lines, { ...all, ...wanted }).map(({ at_ms }) => at_ms);
		expect(moments({})).toEqual([1, 2, 3]);
		expect(moments({ extension: 'hilo' })).toEqual([2, 3]);
		expect(moments({ problems: true })).toEqual([2]);
		expect(moments({ search: 'FUMEE detec' })).toEqual([1]);
		expect(moments({ search: 'hilo ouverte' })).toEqual([3]);
	});

	it('sépare les jours et se copie en texte', () => {
		const late = new Date(2026, 11, 31, 23, 59, 58).getTime();
		const lines = [line(late, 'a'), line(late + 5000, 'b', { level: 'error', extension: 'hilo' })];
		expect(byDay(lines).map(({ day }) => day)).toEqual(['jeudi 31 décembre', 'vendredi 1 janvier']);
		expect(asText(lines)).toBe('2026-12-31 23:59:58 info a\n2027-01-01 00:00:03 error hilo: b');
	});
});
