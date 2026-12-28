import type {
	HeatingMode,
	LastAction,
	Network,
	Node,
	NumberCapability,
	ServerMessage,
	Snapshot,
	SwitchCapability
} from './model';

/** La maison telle que le serveur la décrit. */
export interface LiveHome extends Snapshot {
	simulated: boolean;
	/** Le serveur joint les appareils. */
	online: boolean;
	/** Le numéro du plan, à renvoyer pour le modifier. */
	revision: number;
	unavailable: string[];
	/** Le dernier appui sur les boutons de chaque appareil. */
	actions: Record<string, LastAction>;
	/** Commandes en attente de confirmation : l'appareil, par numéro de commande. */
	pending: Record<number, string>;
	/** Le réseau Zigbee, absent pour une maison simulée. */
	network: LiveNetwork | null;
	/** Le dernier problème à montrer. */
	problem: string | null;
}

export interface LiveNetwork {
	/** Heure de fermeture du réseau selon ce navigateur, ou `null` s'il est fermé. */
	openUntil: number | null;
	/** Zigbee2MQTT contrôle lui-même la présence des appareils. */
	availability: boolean;
	nodes: Node[];
}

function received(network: Network): LiveNetwork {
	const { open_s, ...rest } = network;
	return { openUntil: open_s === null ? null : Date.now() + open_s * 1000, ...rest };
}

export function emptyHome(): LiveHome {
	return {
		simulated: false,
		online: false,
		revision: 0,
		home: { floors: [], devices: [] },
		states: {},
		unavailable: [],
		actions: {},
		pending: {},
		network: null,
		problem: null
	};
}

/** Applique un message du serveur. */
export function apply(live: LiveHome, message: ServerMessage): void {
	switch (message.type) {
		case 'snapshot': {
			const { simulated, online, revision, home, states, unavailable, actions } = message;
			Object.assign(live, { simulated, online, revision, home, states, unavailable, actions });
			live.pending = {};
			live.network = message.network && received(message.network);
			return;
		}
		case 'online':
			live.online = message.online;
			return;
		case 'network':
			live.network = received(message.network);
			return;
		case 'rejected':
			live.problem = `Commande refusée : ${message.reason}.`;
			return;
		case 'alive':
			return;
		case 'event':
			applyEvent(live, message.event);
	}
}

function applyEvent(live: LiveHome, event: Extract<ServerMessage, { type: 'event' }>['event']) {
	const { device } = event;
	switch (event.event) {
		case 'state_changed': {
			const state = event.data;
			// Relire la liste après l'avoir créée : `??=` rend un tableau que Svelte ne suit pas.
			live.states[device] ??= [];
			const states = live.states[device];
			const index = states.findIndex((known) => known.capability === state.capability);
			if (index === -1) states.push(state);
			else states[index] = state;
			return;
		}
		case 'action_triggered':
			live.actions[device] = { at_ms: event.at_ms, action: event.data };
			return;
		case 'availability_changed':
			live.unavailable = live.unavailable.filter((id) => id !== device);
			if (!event.data) live.unavailable.push(device);
			return;
		case 'command_updated': {
			const { id, status } = event.data;
			if (status.status === 'requested' || status.status === 'sent') {
				live.pending[id] = device;
				return;
			}
			delete live.pending[id];
			// Une commande plus récente attend encore : elle a remplacé celle-ci.
			if (status.status === 'failed' && !Object.values(live.pending).includes(device)) {
				const name = live.home.devices.find((known) => known.id === device)?.name ?? device;
				live.problem = `${name} : ${status.reason}.`;
			}
		}
	}
}

export function isOn(live: Snapshot, device: string): boolean {
	return switchOf(live, device, 'power') ?? false;
}

/** Une valeur vraie ou fausse, ou `undefined` si l'appareil ne l'a pas encore donnée. */
export function switchOf(
	{ states }: Snapshot,
	device: string,
	capability: SwitchCapability
): boolean | undefined {
	for (const state of states[device] ?? []) {
		if (state.capability === capability) return state.value as boolean;
	}
	return undefined;
}

/** Une mesure ou un réglage, ou `undefined` si l'appareil ne l'a pas encore donné. */
export function numberOf(
	{ states }: Snapshot,
	device: string,
	capability: NumberCapability
): number | undefined {
	for (const state of states[device] ?? []) {
		if (state.capability === capability) return state.value as number;
	}
	return undefined;
}

export function heatingModeOf({ states }: Snapshot, device: string): HeatingMode | undefined {
	for (const state of states[device] ?? []) {
		if (state.capability === 'heating_mode') return state.value;
	}
	return undefined;
}
