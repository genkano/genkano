import { describe, expect, it } from 'vitest';
import demo from './demo/home.json';
import { emptyHome, type LiveHome } from './live';
import type { Snapshot } from './model';
import {
	climateOf,
	controlIcon,
	dangersOf,
	glanceOf,
	isActive,
	sumOf,
	tabsOf,
	valuesOf
} from './room';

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

	it('range les réglages dans leurs onglets, dans l’ordre reçu', () => {
		const control = (id: string, group?: string) => ({
			id,
			name: id,
			group,
			kind: 'button' as const,
			value: null
		});
		const all = [control('a'), control('b', 'Deux'), control('c', 'Un'), control('d', 'Deux')];
		expect(tabsOf(all)).toEqual({
			direct: [all[0]],
			tabs: [
				{ name: 'Deux', controls: [all[1], all[3]] },
				{ name: 'Un', controls: [all[2]] }
			]
		});
		expect(tabsOf()).toEqual({ direct: [], tabs: [] });
	});

	it('montre une caméra, qui n’a aucune valeur', () => {
		const camera = {
			id: 'c',
			name: 'Entrée',
			placement: null,
			capabilities: [],
			camera: true
		};
		expect(controlIcon(camera)).toBe('camera');
		expect(valuesOf(live, camera)).toBe('Caméra');
		expect(glanceOf(live, camera)).toMatchObject({ available: true, status: 'Caméra' });
		expect(glanceOf({ ...live, unavailable: ['c'] }, camera).status).toBe('Injoignable');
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

	it('signale un danger et sa pièce', () => {
		expect(dangersOf(live)).toEqual([]);
		const states = { 'salle-de-bain.fuite': [{ capability: 'water_leak' as const, value: true }] };
		expect(dangersOf({ ...live, states })).toEqual([
			'Fuite d’eau détectée : Détecteur de fuite, Salle de bain'
		]);
		// Masquer un détecteur ne fait jamais taire son alerte.
		const devices = live.home.devices.map((device) => ({ ...device, hidden: true }));
		expect(dangersOf({ home: { ...live.home, devices }, states })).toHaveLength(1);
	});

	it('décrit un appareil absent ou muet', () => {
		const cover = find('volet-gauche');
		expect(valuesOf({ ...live, unavailable: [cover.id] }, cover)).toBe('Injoignable');
		expect(valuesOf({ ...live, states: {} }, cover)).toBe('Aucune valeur reçue');
		expect(isActive({ ...live, states: {} }, cover)).toBe(false);
		const states = { [cover.id]: [{ capability: 'battery' as const, value: 70 }] };
		expect(valuesOf({ ...live, states }, cover)).toBe('Pile 70\u00a0%');
	});

	it('dit ce que fait un aspirateur', () => {
		const robot = live.home.devices.find(({ id }) => id === 'cuisine.aspirateur')!;
		const doing = (value: 'docked' | 'cleaning'): LiveHome => ({
			...live,
			states: {
				[robot.id]: [
					{ capability: 'vacuum', value },
					{ capability: 'battery', value: 95 }
				]
			}
		});
		expect(controlIcon(robot)).toBe('vacuum');
		expect(isActive(doing('docked'), robot)).toBe(false);
		expect(isActive(doing('cleaning'), robot)).toBe(true);
		expect(glanceOf(doing('cleaning'), robot)).toMatchObject({
			status: 'Nettoie',
			details: ['Pile 95\u00a0%']
		});
	});

	it('montre d’abord la mesure utile et ce que fait l’appareil', () => {
		const heater = find('radiateur');
		const lamp = find('plafonnier');
		const home: LiveHome = {
			...live,
			unavailable: [],
			states: {
				[heater.id]: [
					{ capability: 'target_temperature', value: 220 },
					{ capability: 'heating', value: true },
					{ capability: 'temperature', value: 215 },
					{ capability: 'consumption', value: 850 }
				],
				[lamp.id]: [
					{ capability: 'power', value: false },
					{ capability: 'brightness', value: 60 }
				]
			}
		};
		expect(glanceOf(home, heater)).toEqual({
			available: true,
			value: '21,5\u00a0°C',
			status: 'Chauffe',
			target: 'Consigne 22,0\u00a0°C',
			details: ['850\u00a0W']
		});
		// Une lampe éteinte ne montre pas la luminosité qu'elle aura.
		expect(glanceOf(home, lamp)).toEqual({
			available: true,
			value: undefined,
			status: 'Éteint',
			details: []
		});
		expect(glanceOf({ ...home, unavailable: [lamp.id] }, lamp).status).toBe('Injoignable');
	});

	it('additionne ce que font les appareils d’une extension', () => {
		const heaters = ['a', 'b', 'c'].map((id) => ({
			...find('radiateur'),
			id,
			capabilities: ['heating' as const, 'consumption' as const]
		}));
		const states: LiveHome['states'] = {
			a: [
				{ capability: 'heating', value: true },
				{ capability: 'consumption', value: 900 }
			],
			b: [{ capability: 'heating', value: false }],
			c: [{ capability: 'consumption', value: 500 }]
		};
		expect(sumOf({ ...live, states, unavailable: ['c'] }, heaters)).toEqual({
			heating: 1,
			watts: 900,
			missing: 1
		});
		expect(sumOf(live, []).heating).toBeUndefined();
	});

	it('montre comme une commande un appareil que son extension décrit', () => {
		const robot = { id: 'r', name: 'Robot', placement: null, capabilities: [] };
		const control = { id: 'a', name: 'Bac', kind: 'text' as const, value: 'plein' };
		expect(controlIcon({ ...robot, controls: [control] })).toBeUndefined();
		const device = { ...robot, controls: [{ ...control, kind: 'switch' as const, value: true }] };
		expect(controlIcon(device)).toBe('device');
		expect(valuesOf(emptyHome(), device)).toBe('Réglages');
	});
});
