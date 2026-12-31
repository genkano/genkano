import { describe, expect, it } from 'vitest';
import {
	colorsFor,
	commandsOf,
	newAutomation,
	orderText,
	ordersOf,
	sentence,
	testKey,
	testsOf,
	triggersOf,
	usesSun
} from './automation';
import demo from './demo/home.json';
import type { Automation, Device, Snapshot } from './model';

const home = demo as unknown as Snapshot;
const names = { home: home.home, scenes: [{ id: 1, name: 'Film', commands: [] }] };
const device = (id: string) => home.home.devices.find((known) => known.id === id)!;

function written(part: Partial<Automation>): string {
	const actions: Automation['actions'] = [
		{ do: 'command', device: 'entree.plafonnier', command: 'set_power', value: true }
	];
	return sentence(
		{ ...newAutomation(), triggers: [{ on: 'time', at: '07:00' }], actions, ...part },
		names
	).replaceAll('\u00a0', ' ');
}

describe('la phrase d’une automatisation', () => {
	it('se lit comme on la dirait', () => {
		const text = written({
			triggers: [
				{
					on: 'state',
					device: 'entree.presence',
					test: { comparison: 'equal', capability: 'occupancy', value: true }
				}
			],
			conditions: [{ if: 'sun', up: false }],
			actions: [
				{ do: 'command', device: 'entree.plafonnier', command: 'set_brightness', value: 40 },
				{ do: 'wait', seconds: 120 },
				{ do: 'command', device: 'entree.plafonnier', command: 'set_power', value: false }
			]
		});
		expect(text).toBe(
			'Quand Détecteur de présence (Entrée) détecte quelqu’un, s’il fait nuit, régler la luminosité de Plafonnier (Entrée) à 40 %, attendre 2 minutes puis éteindre Plafonnier (Entrée).'
		);
	});

	it('écrit les mesures, les durées et les jours', () => {
		const text = written({
			triggers: [
				{
					on: 'state',
					device: 'entree.climat',
					test: { comparison: 'above', capability: 'temperature', value: 215 },
					held_s: 3600
				},
				{ on: 'sun', event: 'sunset', offset_min: -30, days: ['saturday', 'sunday'] },
				{ on: 'time', at: '07:00', days: ['monday', 'friday'] },
				{
					on: 'time',
					at: '08:00',
					days: ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday']
				}
			]
		});
		expect(text).toContain('(Entrée) atteint une température de plus de 21,5 °C pendant 1 heure');
		expect(text).toContain('le soleil se couche avec 30 minutes d’avance le week-end');
		expect(text).toContain('il est 07:00 le lundi et vendredi');
		expect(text).toContain('il est 08:00 sauf le dimanche');
	});

	it('garde le sens des conditions imbriquées', () => {
		const day = { if: 'sun', up: true } as const;
		const empty = { if: 'presence', home: false } as const;
		const text = written({
			conditions: [
				{ if: 'any', conditions: [day, empty] },
				{ if: 'not', condition: { if: 'time', after: '22:00', before: '07:00' } }
			],
			actions: [
				{
					do: 'if',
					condition: day,
					then: [{ do: 'scene', scene: 1 }],
					else: [{ do: 'wait', seconds: 1 }]
				}
			]
		});
		expect(text).toBe(
			'Quand il est 07:00, si (il fait jour ou la maison est vide) et il est faux qu’il est entre 22:00 et 07:00, (s’il fait jour, appliquer la scène « Film », sinon attendre 1 seconde).'
		);
	});

	it('signale ce qui a disparu', () => {
		const text = written({
			actions: [
				{ do: 'command', device: 'grenier.lampe', command: 'set_power', value: true },
				{ do: 'scene', scene: 9 }
			]
		});
		expect(text).toContain('allumer un appareil absent puis appliquer la scène absente');
	});
});

describe('les choix proposés', () => {
	it('viennent des capacités de l’appareil', () => {
		const labels = commandsOf(device('entree.radiateur')).map(({ label }) => label);
		expect(labels).toEqual([
			'régler la consigne de',
			'mettre en mode arrêt',
			'mettre en mode auto',
			'mettre en mode manuel'
		]);
		expect(commandsOf(device('entree.climat'))).toEqual([]);
	});

	it('se distinguent tous, pour chaque appareil de la maison', () => {
		for (const known of home.home.devices) {
			for (const choices of [triggersOf(known), testsOf(known, 'holds'), commandsOf(known)]) {
				expect(new Set(choices.map(({ key }) => key)).size).toBe(choices.length);
				expect(new Set(choices.map(({ label }) => label)).size).toBe(choices.length);
			}
		}
	});

	it('reconnaissent un test dont seul le nombre change', () => {
		const test = { comparison: 'above', capability: 'temperature', value: 1 } as const;
		const keys = testsOf(device('entree.climat'), 'holds').map(({ key }) => key);
		expect(keys).toContain(testKey(test));
	});

	it('comparent les blancs en kelvins', () => {
		const white = testsOf(device('entree.plafonnier'), 'holds').filter(({ key }) =>
			key.startsWith('color')
		);
		expect(white.map(({ label }) => label)).toEqual([
			'a un blanc de moins de',
			'a un blanc de plus de'
		]);
	});
});

it('le soleil est trouvé jusque dans les actions', () => {
	expect(usesSun(newAutomation())).toBe(false);
	const inside = { if: 'not', condition: { if: 'sun', up: true } } as const;
	const nested = { do: 'if', condition: inside, then: [] } as const;
	expect(usesSun({ ...newAutomation(), actions: [{ ...nested, then: [] }] })).toBe(true);
});

it('une pièce copiée garde ses réglages, sauf la serrure', () => {
	const states: Snapshot['states'] = {
		'entree.plafonnier': [
			{ capability: 'power', value: true },
			{ capability: 'brightness', value: 30 },
			{ capability: 'color_temperature', value: 400 }
		],
		'entree.lampadaire': [
			{ capability: 'power', value: false },
			{ capability: 'brightness', value: 80 }
		],
		'entree.serrure': [{ capability: 'lock', value: true }],
		'entree.volet-droit': [{ capability: 'cover_position', value: 0 }]
	};
	const orders = ordersOf({ home: home.home, states }, 'entree');
	expect(orders.map(({ device, command, value }) => [device, command, value])).toEqual(
		expect.arrayContaining([
			['entree.plafonnier', 'set_brightness', 30],
			['entree.plafonnier', 'set_color_temperature', 400],
			['entree.lampadaire', 'set_power', false],
			['entree.volet-droit', 'set_cover_position', 0]
		])
	);
	expect(orders).toHaveLength(4);
});

describe('la couleur', () => {
	const lamp: Device = {
		id: 'bandeau',
		name: 'Bandeau',
		placement: { room: 'salon', position: { x: 0, y: 0 } },
		capabilities: ['power', 'color_temperature', 'color']
	};
	const rooms = { floors: [], devices: [lamp] };
	const scene = (saturation: number) =>
		ordersOf(
			{
				home: rooms,
				states: {
					bandeau: [
						{ capability: 'power', value: true },
						{ capability: 'color_temperature', value: 400 },
						{ capability: 'color', value: { hue: 240, saturation } }
					]
				}
			},
			'salon'
		).map(({ command }) => command);

	it('se commande par son nom, sans jamais se comparer', () => {
		const order = commandsOf(lamp).find(({ key }) => key === 'set_color');
		expect(orderText({ device: 'bandeau', ...order!.value }, rooms)).toBe(
			'régler la couleur de Bandeau à rouge'
		);
		expect(testsOf(lamp, 'holds').some(({ value }) => value.capability === 'color')).toBe(false);
	});

	it('entre dans une scène, sauf si la lampe est blanche', () => {
		expect(scene(80)).toEqual(['set_power', 'set_color']);
		expect(scene(0)).toEqual(['set_power', 'set_color_temperature']);
	});

	it('garde un réglage sans nom parmi les choix', () => {
		expect(colorsFor({ hue: 235, saturation: 100 })).toHaveLength(9);
		expect(colorsFor({ hue: 350, saturation: 60 })[0].label).toBe('Rouge, réglage actuel');
	});
});
