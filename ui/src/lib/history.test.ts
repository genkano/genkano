import { describe, expect, it } from 'vitest';
import {
	commonTicks,
	measuresOf,
	runs,
	summarize,
	ticksOf,
	timeTicks,
	valueTicks
} from './history';
import type { Curve, Device, Unit } from './model';

const HOUR = 3600;

function curve(points: Curve['points'], length = 24 * HOUR): Curve {
	const start_s = 1_800_000_000;
	return { start_s, end_s: start_s + length, step_s: 300, points };
}

describe('historique', () => {
	it('montre d’abord le capteur de climat', () => {
		const device = (id: string, capabilities: Device['capabilities']): Device => ({
			id,
			name: id,
			placement: null,
			capabilities
		});
		const measures = measuresOf([
			device('radiateur', ['target_temperature', 'temperature']),
			device('climat', ['temperature', 'humidity', 'battery']),
			device('prise', ['power', 'consumption'])
		]);
		expect(measures.map(({ label }) => label)).toEqual([
			'Température, climat',
			'Température, radiateur',
			'Humidité, climat',
			'Consommation, prise'
		]);
	});

	it('gradue avec des valeurs rondes qui couvrent la courbe', () => {
		expect(valueTicks(curve([[0, 187, 200, 214]]), 'temperature')).toEqual([
			180, 190, 200, 210, 220
		]);
		expect(valueTicks(curve([[0, 40, 60, 830]]), 'power')).toEqual([0, 500, 1000]);
	});

	it('garde une échelle lisible quand rien ne bouge', () => {
		const ticks = valueTicks(curve([[0, 200, 200, 200]]), 'temperature');
		expect(ticks[0]).toBeLessThanOrEqual(190);
		expect(ticks.at(-1)).toBeGreaterThanOrEqual(210);
		expect(valueTicks(curve([[0, 0, 0, 0]]), 'power')[0]).toBe(0);
	});

	it('compte une énergie en watts-heures ronds', () => {
		expect(ticksOf(0, 830 * HOUR, 'energy')).toEqual([0, 500 * HOUR, 1000 * HOUR]);
		// Une veille ne ressemble pas à un four.
		expect(ticksOf(0, HOUR, 'energy').at(-1)).toBe(100 * HOUR);
	});

	it('donne la même échelle aux courbes de même unité', () => {
		const flat = (unit: Unit, value: number) => ({
			unit,
			points: curve([[0, value, value, value]]).points
		});
		const ticks = commonTicks([
			flat('temperature', 180),
			{ unit: 'humidity', points: [] },
			flat('power', 5),
			flat('temperature', 240)
		]);
		expect([ticks.temperature?.[0], ticks.temperature?.at(-1)]).toEqual([180, 240]);
		expect(ticks.power?.[0]).toBe(0);
		expect(ticks.humidity).toBeUndefined();
	});

	it('place les repères à des heures rondes', () => {
		const hours = timeTicks(curve([])).map(({ at_s }) => new Date(at_s * 1000).getHours());
		expect(hours.length).toBeGreaterThanOrEqual(4);
		expect(hours.every((hour) => hour % 6 === 0)).toBe(true);
		expect(timeTicks(curve([], 7 * 24 * HOUR))).toHaveLength(7);
		expect(timeTicks(curve([], 30 * 24 * HOUR)).length).toBeGreaterThanOrEqual(5);
	});

	it('coupe la courbe quand des mesures manquent', () => {
		const parts = runs(
			curve([
				[0, 1, 1, 1],
				[300, 1, 1, 1],
				[1200, 1, 1, 1]
			])
		);
		expect(parts.map((part) => part.length)).toEqual([2, 1]);
	});

	it('résume les extrêmes et la moyenne', () => {
		const text = summarize(
			curve([
				[0, 190, 200, 205],
				[300, 200, 210, 221]
			]),
			'temperature'
		);
		expect(text).toBe('De 19,0 °C à 22,1 °C, 20,5 °C en moyenne');
	});
});
