import { pared } from './details';
import { t } from './i18n';
import { said } from './i18n/phrases';
import type {
	Color,
	Control,
	Device,
	DrawnMap,
	EsphomeNetwork,
	ExtensionCard,
	ExtensionScreen,
	HeatingMode,
	LastAction,
	LinkedNetwork,
	MatterNetwork,
	Network,
	Node,
	NumberCapability,
	ServerMessage,
	Vacuum,
	Snapshot,
	Source,
	SwitchCapability,
	Theme
} from './model';

/** La maison telle que le serveur la décrit. */
export interface LiveHome extends Snapshot {
	simulated: boolean;
	/** Les programmes injoignables, parmi ceux que la maison utilise. */
	offline: Source[];
	/** Le numéro du plan, à renvoyer pour le modifier. */
	revision: number;
	unavailable: string[];
	/** Le dernier appui sur les boutons de chaque appareil. */
	actions: Record<string, LastAction>;
	/** Commandes en attente de confirmation : l'appareil, par numéro de commande. */
	pending: Record<number, string>;
	/** Le réseau Zigbee, si la maison en a un. */
	network: LiveNetwork | null;
	/** Le réseau Matter, si la maison en a un. */
	matter: MatterNetwork | null;
	/** Les appareils ESPHome, si la maison peut en avoir. */
	esphome: EsphomeNetwork | null;
	/** Les extensions qui relient des appareils du réseau, et ces appareils. */
	linked: LinkedNetwork[];
	/** L'apparence de la maison, inconnue avant la première réponse. */
	theme: Theme | null;
	/** Ce que montrent les extensions. */
	cards: ExtensionCard[];
	/** Les écrans que les extensions ajoutent. */
	screens: ExtensionScreen[];
	/** Une extension exécute les automatisations. */
	automated: boolean;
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
		offline: [],
		revision: 0,
		home: { floors: [], devices: [] },
		states: {},
		unavailable: [],
		actions: {},
		pending: {},
		network: null,
		matter: null,
		esphome: null,
		linked: [],
		theme: null,
		cards: [],
		screens: [],
		// Presque toujours vrai : la navigation ne bouge pas pendant la connexion.
		automated: true,
		problem: null
	};
}

/** Marque les caméras parmi les appareils de la maison. */
function film(live: LiveHome, cameras: string[]) {
	for (const device of live.home.devices) device.camera = cameras.includes(device.id);
}

/** Marque les appareils que les écrans ne montrent pas. */
function hide(live: LiveHome, hidden: string[]) {
	for (const device of live.home.devices) device.hidden = hidden.includes(device.id);
}

/** Donne à chaque appareil les informations à ne pas montrer. */
function conceal(live: LiveHome, concealed: Record<string, string[]>) {
	for (const device of live.home.devices) device.concealed = concealed[device.id];
}

/**
 * Les appareils à montrer, sans leurs informations masquées. Un danger, une automatisation ou un total de la maison
 * compte aussi les autres.
 */
export const shownOf = ({ home }: Pick<Snapshot, 'home'>): Device[] =>
	home.devices.filter(({ hidden }) => !hidden).map(pared);

/** Donne à chaque appareil les réglages que son extension décrit. */
function equip(live: LiveHome, controls: Record<string, Control[]>) {
	for (const device of live.home.devices) device.controls = controls[device.id];
}

/** Donne à chaque appareil le plan que son extension dessine. */
function draw(live: LiveHome, maps: Record<string, DrawnMap>) {
	for (const device of live.home.devices) device.map = maps[device.id];
}

/** Applique un message du serveur. */
export function apply(live: LiveHome, message: ServerMessage): void {
	switch (message.type) {
		case 'snapshot': {
			const { simulated, offline, revision, home, states, unavailable, actions, matter } = message;
			Object.assign(live, { simulated, offline, revision, home, states, unavailable, actions });
			hide(live, message.hidden);
			conceal(live, message.concealed);
			film(live, message.cameras);
			equip(live, message.controls);
			draw(live, message.maps);
			live.matter = matter;
			live.esphome = message.esphome;
			live.linked = message.linked;
			live.theme = message.theme;
			live.cards = message.cards;
			live.screens = message.screens;
			live.automated = message.automated;
			live.pending = {};
			live.network = message.network && received(message.network);
			return;
		}
		case 'hidden':
			hide(live, message.hidden);
			return;
		case 'concealed':
			conceal(live, message.concealed);
			return;
		case 'cameras':
			film(live, message.cameras);
			return;
		case 'controls':
			equip(live, message.controls);
			return;
		case 'maps':
			draw(live, message.maps);
			return;
		case 'marks': {
			const map = live.home.devices.find(({ id }) => id === message.device)?.map;
			if (map) map.marks = message.marks;
			return;
		}
		case 'reading': {
			const device = live.home.devices.find(({ id }) => id === message.device);
			const control = device?.controls?.find(({ id }) => id === message.control);
			if (control) control.value = message.value;
			return;
		}
		case 'offline':
			live.offline = message.offline;
			return;
		case 'network':
			live.network = received(message.network);
			return;
		case 'matter':
			live.matter = message.matter;
			return;
		case 'esphome':
			live.esphome = message.esphome;
			return;
		case 'linked':
			live.linked = message.linked;
			return;
		case 'theme':
			live.theme = message.theme;
			return;
		case 'cards':
			live.cards = message.cards;
			return;
		case 'screens':
			live.screens = message.screens;
			return;
		case 'automated':
			live.automated = message.automated;
			return;
		case 'rejected':
			live.problem = t('Commande refusée : {reason}.', { reason: said(message.reason) });
			return;
		// La connexion les relit : ils ne décrivent pas la maison.
		case 'phrases':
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
				live.problem = t('{name} : {reason}.', { name, reason: said(status.reason) });
			}
		}
	}
}

/** Un appareil physique et le réseau où il se trouve. */
export interface Member extends Node {
	/** `linked` : l'extension nommée par `extension` le relie. */
	source: Source | 'linked';
	extension?: string;
	/** Il demande un accord sur son écran, au lieu d'un code. */
	consent?: boolean;
	/** Unique dans toute la maison, contrairement à l'adresse. */
	key: string;
}

/** Les appareils physiques de tous les réseaux. */
export function membersOf({ network, matter, esphome, linked }: LiveHome): Member[] {
	const from = (source: Source, nodes: Node[] = []) =>
		nodes.map((node) => ({ ...node, source, key: `${source}/${node.address}` }));
	return [
		...from('zigbee', network?.nodes),
		...from('matter', matter?.nodes),
		...from('esphome', esphome?.nodes),
		...linked.flatMap(({ extension, consent, nodes }) =>
			nodes.map((node) => ({
				...node,
				source: 'linked' as const,
				extension,
				consent,
				key: `${extension}/${node.address}`
			}))
		)
	];
}

/** Au moins une partie de la maison répond. */
export function reachable(live: LiveHome): boolean {
	const { simulated, offline, network, matter, esphome, linked } = live;
	// Toute maison peut avoir des appareils ESPHome : sans eux, rien n'est à joindre.
	const networks = [
		network,
		matter,
		esphome?.nodes.length,
		...linked.map(({ nodes }) => nodes.length)
	].filter(Boolean).length;
	return (
		simulated ||
		// Sans réseau, les appareils peuvent venir d’extensions.
		offline.length === 0 ||
		networks > offline.length
	);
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

/** Le total d'une mesure dans la maison, sans les appareils injoignables. */
export function totalOf(live: LiveHome, capability: NumberCapability): number {
	return live.home.devices
		.filter(({ id }) => !live.unavailable.includes(id))
		.reduce((sum, { id }) => sum + (numberOf(live, id, capability) ?? 0), 0);
}

export function heatingModeOf({ states }: Snapshot, device: string): HeatingMode | undefined {
	for (const state of states[device] ?? []) {
		if (state.capability === 'heating_mode') return state.value;
	}
	return undefined;
}

/** Ce que fait un aspirateur, ou `undefined` s'il ne l'a pas encore dit. */
export function vacuumOf({ states }: Snapshot, device: string): Vacuum | undefined {
	for (const state of states[device] ?? []) {
		if (state.capability === 'vacuum') return state.value;
	}
	return undefined;
}

/** La couleur d'une lampe, ou `undefined` si elle ne l'a pas encore donnée. */
export function colorOf({ states }: Snapshot, device: string): Color | undefined {
	for (const state of states[device] ?? []) {
		if (state.capability === 'color') return state.value;
	}
	return undefined;
}
