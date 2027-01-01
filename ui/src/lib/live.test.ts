import { describe, expect, it } from 'vitest';
import { gesture, lastPress, readingText, describe as text } from './format';
import {
	apply,
	emptyHome,
	isOn,
	membersOf,
	numberOf,
	reachable,
	shownOf,
	type LiveHome
} from './live';
import { ORIGINAL } from './theme';
import type { CommandStatus, HomeEvent, State } from './model';

function lampHome(): LiveHome {
	const live = emptyHome();
	apply(live, {
		type: 'snapshot',
		simulated: false,
		offline: [],
		revision: 0,
		home: {
			floors: [],
			devices: [{ id: 'a', name: 'Lustre', placement: null, capabilities: ['power'] }]
		},
		states: { a: [{ capability: 'power', value: false }] },
		unavailable: [],
		hidden: [],
		concealed: {},
		cameras: [],
		controls: {},
		maps: {},
		actions: {},
		network: null,
		matter: null,
		esphome: null,
		linked: [],
		theme: ORIGINAL,
		cards: [],
		screens: [],
		automated: true,
		phrases: 0
	});
	return live;
}

function send(live: LiveHome, event: HomeEvent) {
	apply(live, { type: 'event', event });
}

function command(live: LiveHome, id: number, status: CommandStatus) {
	send(live, { at_ms: 0, device: 'a', event: 'command_updated', data: { id, status } });
}

describe('état en direct', () => {
	it('remplace la valeur d’une capacité sans toucher aux autres', () => {
		const live = lampHome();
		const change = { at_ms: 0, device: 'a', event: 'state_changed' } as const;
		send(live, { ...change, data: { capability: 'brightness', value: 40 } });
		send(live, { ...change, data: { capability: 'power', value: true } });
		expect(live.states.a).toHaveLength(2);
		expect(isOn(live, 'a')).toBe(true);
		expect(numberOf(live, 'a', 'brightness')).toBe(40);
	});

	it('suit une commande jusqu’à sa confirmation', () => {
		const live = lampHome();
		command(live, 1, { status: 'requested' });
		command(live, 1, { status: 'sent' });
		expect(live.pending).toEqual({ 1: 'a' });
		command(live, 1, { status: 'confirmed' });
		expect(live.pending).toEqual({});
		expect(live.problem).toBeNull();
	});

	it('réunit les appareils des deux réseaux', () => {
		const live = lampHome();
		// Ses appareils viennent d’une extension.
		expect(reachable(live)).toBe(true);
		const health = {
			silent: false,
			last_heard_ms: null,
			battery: null,
			weak_battery: false,
			weak_link: false
		};
		const node = {
			address: '1',
			name: 'x',
			product: null,
			progress: 'ready',
			devices: [],
			health
		} as const;
		const nodes = [{ ...node, devices: [] }];
		apply(live, { type: 'network', network: { open_s: null, availability: true, nodes } });
		apply(live, { type: 'matter', matter: { bluetooth: false, nodes } });
		expect(membersOf(live).map(({ key }) => key)).toEqual(['zigbee/1', 'matter/1']);
		apply(live, { type: 'offline', offline: ['matter'] });
		expect(reachable(live)).toBe(true);
		apply(live, { type: 'offline', offline: ['zigbee', 'matter'] });
		expect(reachable(live)).toBe(false);
		// Une maison sans appareil ESPHome n'a rien de plus à joindre.
		apply(live, { type: 'esphome', esphome: { nodes: [] } });
		expect(reachable(live)).toBe(false);
		apply(live, { type: 'esphome', esphome: { nodes } });
		expect(reachable(live)).toBe(true);
		expect(membersOf(live).at(-1)?.key).toBe('esphome/1');
		// Une extension relie un appareil qui porte le même numéro.
		apply(live, {
			type: 'linked',
			linked: [{ extension: 'cast', name: 'Google Cast', consent: false, nodes }]
		});
		expect(membersOf(live).at(-1)).toMatchObject({
			key: 'cast/1',
			extension: 'cast',
			consent: false
		});
	});

	it('compte le temps d’ouverture du réseau avec l’horloge du navigateur', () => {
		const live = lampHome();
		expect(live.network).toBeNull();
		apply(live, { type: 'network', network: { open_s: 200, availability: true, nodes: [] } });
		expect((live.network?.openUntil ?? 0) - Date.now()).toBeGreaterThan(199_000);
		apply(live, { type: 'network', network: { open_s: null, availability: true, nodes: [] } });
		expect(live.network?.openUntil).toBeNull();
	});

	it('explique un échec, sauf pour une commande remplacée', () => {
		const live = lampHome();
		command(live, 1, { status: 'sent' });
		command(live, 2, { status: 'requested' });
		command(live, 1, { status: 'failed', reason: 'remplacée' });
		expect(live.problem).toBeNull();
		command(live, 2, { status: 'failed', reason: 'pas de réponse' });
		expect(live.problem).toBe('Lustre : pas de réponse.');
	});

	it('suit les appareils injoignables', () => {
		const live = lampHome();
		const event = { at_ms: 0, device: 'a', event: 'availability_changed' } as const;
		send(live, { ...event, data: false });
		send(live, { ...event, data: false });
		expect(live.unavailable).toEqual(['a']);
		send(live, { ...event, data: true });
		expect(live.unavailable).toEqual([]);
	});

	it('ne montre plus un appareil masqué, mais suit toujours ses valeurs', () => {
		const live = lampHome();
		apply(live, { type: 'hidden', hidden: ['a', 'absent'] });
		expect(shownOf(live)).toEqual([]);
		const data = { capability: 'power', value: true } as const;
		send(live, { at_ms: 0, device: 'a', event: 'state_changed', data });
		expect(isOn(live, 'a')).toBe(true);
		apply(live, { type: 'hidden', hidden: [] });
		expect(shownOf(live)).toHaveLength(1);
	});

	it('oublie les commandes en attente après une reconnexion', () => {
		const live = lampHome();
		command(live, 1, { status: 'sent' });
		apply(live, {
			type: 'snapshot',
			...lampHome(),
			hidden: [],
			concealed: {},
			cameras: [],
			controls: {},
			maps: {},
			network: null,
			matter: null,
			esphome: null,
			linked: [],
			theme: ORIGINAL,
			phrases: 0
		});
		expect(live.pending).toEqual({});
	});

	it('reçoit la première valeur d’un appareil dans un état suivi par Svelte', () => {
		const live = lampHome();
		// Comme `$state` : le tableau gardé n'est pas celui qui a été donné.
		live.states = new Proxy<LiveHome['states']>(
			{},
			{ set: (target, key, value) => Reflect.set(target, key, [...(value as State[])]) }
		);
		const data = { capability: 'water_leak', value: true } as const;
		send(live, { at_ms: 0, device: 'a', event: 'state_changed', data });
		expect(live.states.a).toEqual([data]);
	});

	it('écrit un nombre réglé par une extension avec ses décimales et son unité', () => {
		const range = { min: 0, max: 30, step: 5, decimals: 1, unit: 'L/h' };
		const control = { id: 'eau', name: 'Eau', kind: 'number' as const, value: 15, ...range };
		expect(readingText(control, 15)).toBe('1,5\u00a0L/h');
		expect(readingText({ ...control, decimals: 0, unit: null }, 15)).toBe('15');
	});

	it('attache à chaque appareil les réglages que son extension décrit', () => {
		const live = lampHome();
		const control = { id: 'turbo', name: 'Turbo', kind: 'switch' as const, value: null };
		apply(live, { type: 'controls', controls: { a: [control] } });
		apply(live, { type: 'reading', device: 'a', control: 'turbo', value: true });
		apply(live, { type: 'reading', device: 'a', control: 'absent', value: true });
		expect(live.home.devices[0].controls).toEqual([{ ...control, value: true }]);
		apply(live, { type: 'controls', controls: {} });
		expect(live.home.devices[0].controls).toBeUndefined();
	});
	it('dessine le plan d’un appareil et déplace ses repères', () => {
		const live = emptyHome();
		live.home.devices = [{ id: 'a', name: 'A', placement: null, capabilities: [] }];
		const map = { width: 4, height: 4, zones: [], marks: [] };
		apply(live, { type: 'maps', maps: { a: map } });
		apply(live, { type: 'marks', device: 'a', marks: [{ sign: 'device', at: [1, 2] }] });
		apply(live, { type: 'marks', device: 'absent', marks: [] });
		expect(live.home.devices[0].map?.marks).toEqual([{ sign: 'device', at: [1, 2] }]);
		apply(live, { type: 'maps', maps: {} });
		expect(live.home.devices[0].map).toBeUndefined();
	});

	it('marque les caméras', () => {
		const live = lampHome();
		expect(live.home.devices[0].camera).toBe(false);
		apply(live, { type: 'cameras', cameras: ['a'] });
		expect(live.home.devices[0].camera).toBe(true);
	});

	it('remplace les cartes des extensions', () => {
		const live = lampHome();
		const card = { extension: 'a', name: 'A', id: 'b', title: 'B', lines: [], buttons: [] };
		apply(live, { type: 'cards', cards: [card] });
		expect(live.cards).toEqual([card]);
		apply(live, { type: 'cards', cards: [] });
		expect(live.cards).toEqual([]);
	});

	it('garde le dernier appui sur un bouton', () => {
		const live = lampHome();
		send(live, { at_ms: 5, device: 'a', event: 'action_triggered', data: 'hold' });
		send(live, { at_ms: 9, device: 'a', event: 'action_triggered', data: 'single' });
		expect(live.actions).toEqual({ a: { at_ms: 9, action: 'single' } });
	});

	it('écrit les actions en français', () => {
		expect(gesture('single')).toBe('Appui simple');
		expect(gesture('1_double')).toBe('Bouton 1, appui double');
		expect(gesture('brightness_move_up')).toBe('Luminosité plus');
		expect(gesture('flip90')).toBe('Flip90');
		const noon = new Date(2026, 11, 28, 12, 5);
		const press = { at_ms: noon.getTime(), action: 'on' };
		expect(lastPress(press, noon)).toBe('Marche, à 12:05');
		expect(lastPress(press, new Date(2026, 11, 30))).toBe('Marche, le 28 décembre à 12:05');
	});

	it('écrit les valeurs en français', () => {
		expect(text({ capability: 'temperature', value: 214 })).toBe('21,4 °C');
		expect(text({ capability: 'color_temperature', value: 370 })).toBe('Blanc 2700 K');
		expect(text({ capability: 'contact', value: true })).toBe('Ouvert');
	});
});
