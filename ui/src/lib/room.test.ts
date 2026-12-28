import { describe, expect, it } from 'vitest';
import demo from './demo/home.json';
import { emptyHome, type LiveHome } from './live';
import type { Snapshot } from './model';
import { climateOf, controlIcon, isActive, valuesOf } from './room';

const live: LiveHome = { ...emptyHome(), ...(demo as Snapshot) };
const devices = live.home.devices.filter(({ placement }) => placement?.room === 'entree');
const find = (name: string) => devices.find(({ id }) => id === `entree.${name}`)!;

describe('pièce', () => {
	it('distingue les commandes des capteurs', () => {
		expect(
			['plafonnier', 'prise', 'volet-gauche', 'radiateur', 'serrure', 'climat'].map((name) =>
				controlIcon(find(name))
			)
		).toEqual(['lamp', 'plug', 'cover', 'heating', 'lock', undefined]);
	});

	it('préfère le capteur de climat au radiateur', () => {
		const home = {
			...live,
			states: {
				'entree.radiateur': [{ capability: 'temperature' as const, value: 300 }],
				'entree.climat': [
					{ capability: 'temperature' as const, value: 214 },
					{ capability: 'humidity' as const, value: 44 }
				]
			}
		};
		const order = [find('radiateur'), find('climat')];
		expect(climateOf(home, order)).toEqual(['21,4 °C', 'Humidité 44 %']);
		expect(climateOf({ ...home, unavailable: ['entree.climat'] }, order)).toEqual(['30,0 °C']);
		expect(climateOf(home, [])).toEqual([]);
	});

	it('décrit un appareil absent ou muet', () => {
		const cover = find('volet-gauche');
		expect(valuesOf({ ...live, unavailable: [cover.id] }, cover)).toBe('Injoignable');
		expect(valuesOf({ ...live, states: {} }, cover)).toBe('Aucune valeur reçue');
		expect(isActive({ ...live, states: {} }, cover)).toBe(false);
	});
});
