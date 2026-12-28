import { describe, expect, it } from 'vitest';
import { describe as text } from './format';
import { apply, emptyHome, isOn, numberOf, type LiveHome } from './live';
import type { CommandStatus, HomeEvent } from './model';

function lampHome(): LiveHome {
	const live = emptyHome();
	apply(live, {
		type: 'snapshot',
		simulated: false,
		online: true,
		revision: 0,
		home: {
			floors: [],
			devices: [{ id: 'a', name: 'Lustre', placement: null, capabilities: ['power'] }]
		},
		states: { a: [{ capability: 'power', value: false }] },
		unavailable: [],
		network: null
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

	it('compte le temps d’ouverture du réseau avec l’horloge du navigateur', () => {
		const live = lampHome();
		expect(live.network).toBeNull();
		apply(live, { type: 'network', network: { open_s: 200, nodes: [] } });
		expect((live.network?.openUntil ?? 0) - Date.now()).toBeGreaterThan(199_000);
		apply(live, { type: 'network', network: { open_s: null, nodes: [] } });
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

	it('oublie les commandes en attente après une reconnexion', () => {
		const live = lampHome();
		command(live, 1, { status: 'sent' });
		apply(live, { type: 'snapshot', ...lampHome(), network: null });
		expect(live.pending).toEqual({});
	});

	it('écrit les valeurs en français', () => {
		expect(text({ capability: 'temperature', value: 214 })).toBe('21,4 °C');
		expect(text({ capability: 'color_temperature', value: 370 })).toBe('Blanc 2700 K');
		expect(text({ capability: 'contact', value: true })).toBe('Ouvert');
	});
});
