import { describe, expect, it } from 'vitest';
import {
	commonTicks,
	firstChoice,
	measuresOf,
	runs,
	summarize,
	timeTicks,
	valueTicks
} from './history';
import { emptyHome } from './live';
import type { Curve, Device } from './model';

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
		expect(valueTicks(curve([[0, 40, 60, 830]]), 'consumption')).toEqual([0, 500, 1000]);
	});

	it('garde une échelle lisible quand rien ne bouge', () => {
		const ticks = valueTicks(curve([[0, 200, 200, 200]]), 'temperature');
		expect(ticks[0]).toBeLessThanOrEqual(190);
		expect(ticks.at(-1)).toBeGreaterThanOrEqual(210);
		expect(valueTicks(curve([[0, 0, 0, 0]]), 'consumption')[0]).toBe(0);
	});

	it('donne la même échelle à plusieurs courbes', () => {
		const ticks = commonTicks(
			[curve([[0, 180, 180, 180]]), curve([]), curve([[0, 240, 240, 240]])],
			'temperature'
		);
		expect([ticks[0], ticks.at(-1)]).toEqual([180, 240]);
		expect(commonTicks([curve([])], 'temperature')).toEqual([]);
	});

	it('montre d’abord les plus gros consommateurs', () => {
		const live = emptyHome();
		const measures = ['a', 'b', 'c', 'd', 'e'].map((device, watts) => {
			live.states[device] = [{ capability: 'consumption', value: watts }];
			return { key: device, device, capability: 'consumption' as const, label: device };
		});
		expect(firstChoice(measures, live)).toEqual(['e', 'd', 'c', 'b']);
	});

	it('place les repères à des heures rondes', () => {
		const hours = timeTicks(curve([]), 'day').map(({ at_s }) => new Date(at_s * 1000).getHours());
		expect(hours.length).toBeGreaterThanOrEqual(4);
		expect(hours.every((hour) => hour % 6 === 0)).toBe(true);
		expect(timeTicks(curve([], 7 * 24 * HOUR), 'week')).toHaveLength(7);
		expect(timeTicks(curve([], 30 * 24 * HOUR), 'month').length).toBeGreaterThanOrEqual(5);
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
