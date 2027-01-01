import { describe, expect, it } from 'vitest';
import { concealedAfter, detailsOf } from './details';
import { emptyHome, shownOf, type LiveHome } from './live';
import { climateOf, glanceOf, valuesOf } from './room';
import type { Device } from './model';

const sensor: Device = {
	id: 'a',
	name: 'Bureau',
	placement: null,
	capabilities: ['power', 'temperature', 'humidity', 'battery'],
	actions: ['single'],
	controls: [{ id: 'led', name: 'Voyant', kind: 'text', value: 'bleu' }]
};

function home(concealed?: string[]): LiveHome {
	return {
		...emptyHome(),
		home: { floors: [], devices: [{ ...sensor, concealed }] },
		states: {
			a: [
				{ capability: 'temperature', value: 210 },
				{ capability: 'humidity', value: 40 },
				{ capability: 'battery', value: 80 }
			]
		},
		actions: { a: { at_ms: 0, action: 'single' } }
	};
}

const first = (live: LiveHome) => shownOf(live)[0]!;

describe('informations d’un appareil', () => {
	it('se proposent toutes, sauf la commande principale', () => {
		const live = home(['battery']);
		const details = detailsOf(live, live.home.devices[0]!);
		expect(details.map(({ key, shown }) => [key, shown])).toEqual([
			['temperature', true],
			['humidity', true],
			['battery', false],
			['action', true],
			['control:led', true]
		]);
		expect(details[0]).toMatchObject({ name: 'Température', value: '21,0 °C' });
		expect(details[2]).toMatchObject({ name: 'Pile', value: '80 %' });
		expect(details[4]).toMatchObject({ name: 'Voyant', value: 'bleu' });
	});

	it('disparaissent de tous les textes une fois masquées', () => {
		const live = home(['humidity', 'battery', 'action', 'control:led']);
		const device = first(live);
		expect(device.capabilities).toEqual(['power', 'temperature']);
		expect(device.controls).toBeUndefined();
		expect(valuesOf(live, device)).toBe('21,0\u00a0°C');
		expect(glanceOf(live, device)).toMatchObject({ value: '21,0\u00a0°C', details: [] });
		expect(climateOf(live, [device])).toEqual(['21,0 °C']);
	});

	it('ne font pas croire à un appareil muet quand tout est masqué', () => {
		const live = home(['temperature', 'humidity', 'battery', 'action', 'control:led']);
		const device = first(live);
		expect(valuesOf(live, device)).toBe('');
		expect(glanceOf(live, device)).toMatchObject({ available: true, status: undefined });
		expect(climateOf(live, [device])).toEqual([]);
	});

	it('gardent le choix fait pour un réglage absent', () => {
		const device = { ...sensor, concealed: ['control:parti', 'battery'] };
		expect(concealedAfter(device, 'battery', true)).toEqual(['control:parti']);
		expect(concealedAfter(device, 'humidity', false)).toEqual([
			'control:parti',
			'battery',
			'humidity'
		]);
	});
});
