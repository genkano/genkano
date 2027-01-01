import { t } from './i18n';
import type { IconName } from './components/Icon.svelte';
import { pressOf, statesOf } from './details';
import { amount, describe, lastPress } from './format';
import { isOn, numberOf, switchOf, vacuumOf, type LiveHome } from './live';
import type { Capability, Control, Device, State } from './model';

/** Ce qui se commande, et son icône, du plus courant au plus rare. */
const CONTROLS: [Capability, IconName][] = [
	['brightness', 'lamp'],
	['cover_position', 'cover'],
	['target_temperature', 'heating'],
	['lock', 'lock'],
	['vacuum', 'vacuum'],
	['volume', 'media'],
	['playing', 'media'],
	['power', 'plug']
];

/** L'icône d'un appareil qui se commande ou se regarde, ou `undefined` pour un capteur. */
export function controlIcon(device: Device): IconName | undefined {
	if (device.camera) return 'camera';
	const known = CONTROLS.find(([capability]) => device.capabilities.includes(capability));
	const adjustable = device.controls?.some(({ kind }) => kind !== 'text');
	return known?.[1] ?? (adjustable ? 'device' : undefined);
}

/** Les réglages rangés par onglet, et ceux qui restent avec les commandes de l'appareil. */
export function tabsOf(controls: Control[] = []) {
	const names = new Set(controls.flatMap(({ group }) => group ?? []));
	return {
		direct: controls.filter(({ group }) => !group),
		tabs: [...names].map((name) => ({
			name,
			controls: controls.filter(({ group }) => group === name)
		}))
	};
}

const DANGERS: Capability[] = ['smoke', 'carbon_monoxide', 'water_leak'];

/** Une valeur normale qui n'apprend rien à la personne. */
function isQuiet({ capability, value }: State): boolean {
	return (capability === 'lock_jammed' || capability === 'carbon_monoxide') && !value;
}

/** Les dangers signalés par les détecteurs, et où. */
export function dangersOf({ home, states }: Pick<LiveHome, 'home' | 'states'>): string[] {
	const rooms = home.floors.flatMap((floor) => floor.rooms);
	return home.devices.flatMap(({ id, name, placement }) => {
		const room = rooms.find((room) => room.id === placement?.room);
		const place = room ? `${name}, ${room.name}` : name;
		return (states[id] ?? [])
			.filter(({ capability, value }) => DANGERS.includes(capability) && value === true)
			.map((state) => t('{value} : {place}', { value: describe(state), place }));
	});
}

/** L'appareil est ouvert, allumé, chauffe, joue, nettoie ou est déverrouillé : son icône s'éclaire. */
export function isActive(live: LiveHome, device: Device): boolean {
	if (device.capabilities.includes('power')) return isOn(live, device.id);
	return (
		(numberOf(live, device.id, 'cover_position') ?? 0) > 0 ||
		switchOf(live, device.id, 'heating') === true ||
		switchOf(live, device.id, 'lock') === false ||
		switchOf(live, device.id, 'playing') === true ||
		vacuumOf(live, device.id) === 'cleaning'
	);
}

/** Ce qu'on écrit d'un appareil sans aucune valeur connue. */
function silentText(device: Device): string {
	if (device.camera) return t('Caméra');
	return device.controls ? t('Réglages') : t('Aucune valeur reçue');
}

/** L'appareil a dit quelque chose, mais rien de ce qui se montre. */
const isPared = (live: LiveHome, device: Device) =>
	!!device.concealed?.length &&
	((live.states[device.id] ?? []).length > 0 || !!live.actions[device.id]);

/** Les valeurs d'un appareil en une ligne. */
export function valuesOf(live: LiveHome, device: Device): string {
	if (live.unavailable.includes(device.id)) return t('Injoignable');
	const press = pressOf(live, device);
	const values = statesOf(live, device)
		.filter((state) => !isQuiet(state))
		.map(describe);
	const text = [...(press ? [lastPress(press)] : []), ...values].join(', ');
	return bound(text) || (isPared(live, device) ? '' : silentText(device));
}

/** Ce qu'un appareil montre au premier regard. */
export interface Glance {
	available: boolean;
	/** La mesure la plus utile, en grand. */
	value?: string;
	/** Ce qu'il fait en ce moment, en un mot ou deux. */
	status?: string;
	/** La consigne, à écrire là où elle ne se règle pas. */
	target?: string;
	details: string[];
}

const DOING: Capability[] = ['heating', 'vacuum', 'power'];
const MEASURED: Capability[] = ['temperature', 'consumption', 'humidity'];

/** Une mesure sans son nom, que sa carte rend évident. */
const short = ({ capability, value }: State) =>
	capability === 'humidity' || capability === 'brightness'
		? amount('humidity', value)
		: describe({ capability, value } as State);

/** Les valeurs d'un appareil, de la plus utile à la moins utile. */
export function glanceOf(live: LiveHome, device: Device): Glance {
	if (live.unavailable.includes(device.id)) {
		return { available: false, status: t('Injoignable'), details: [] };
	}
	const states = statesOf(live, device).filter((state) => !isQuiet(state));
	const first = (wanted: Capability[]) =>
		wanted.map((one) => states.find(({ capability }) => capability === one)).find(Boolean);
	const dimmed = device.capabilities.includes('brightness');
	const on = isOn(live, device.id);
	const main = first(dimmed ? ['brightness'] : MEASURED);
	const doing = first(DOING);
	const press = pressOf(live, device);
	const target = first(['target_temperature']);
	const rest = states.filter((state) => state !== main && state !== doing && state !== target);
	const shown = main && (!dimmed || on) ? main : undefined;
	const details = [...(press ? [lastPress(press)] : []), ...rest.map(describe)].map(bound);
	return {
		available: true,
		value: shown && bound(short(shown)),
		status: doing
			? describe(doing)
			: states.length > 0 || isPared(live, device) || (device.controls && !device.camera)
				? undefined
				: silentText(device),
		target: target && bound(describe(target)),
		details
	};
}

/** Le chauffage d'abord, puis les lampes, le reste, et enfin ceux qui ne répondent pas. */
export function rankOf(live: LiveHome, device: Device): number {
	if (live.unavailable.includes(device.id)) return 3;
	const icon = controlIcon(device);
	return icon === 'heating' ? 0 : icon === 'lamp' ? 1 : 2;
}

/** Ce que font ensemble les appareils d'une extension. */
export function sumOf(live: LiveHome, devices: Device[]) {
	const reached = devices.filter(({ id }) => !live.unavailable.includes(id));
	const able = (wanted: Capability) =>
		reached.filter(({ capabilities }) => capabilities.includes(wanted));
	const heaters = able('heating');
	const meters = able('consumption');
	return {
		heating: heaters.length
			? heaters.filter(({ id }) => switchOf(live, id, 'heating')).length
			: undefined,
		watts: meters.length
			? meters.reduce((sum, { id }) => sum + (numberOf(live, id, 'consumption') ?? 0), 0)
			: undefined,
		missing: devices.length - reached.length
	};
}

/** Une unité ne quitte pas son nombre en fin de ligne. */
export function bound(text: string): string {
	return text.replace(/(?<=\d) (?=[°%WK]|lux)/g, '\u00a0');
}

/** La température et l'humidité d'une pièce, d'abord selon un capteur de climat. */
export function climateOf(live: LiveHome, devices: Device[]): string[] {
	const measures = devices
		.filter(({ id }) => !live.unavailable.includes(id))
		.map(({ id, concealed }) => ({
			temperature: concealed?.includes('temperature')
				? undefined
				: numberOf(live, id, 'temperature'),
			humidity: concealed?.includes('humidity') ? undefined : numberOf(live, id, 'humidity')
		}));
	// Un radiateur mesure sa propre chaleur : il ne sert qu'à défaut d'un capteur.
	const best =
		measures.find(
			({ temperature, humidity }) => temperature !== undefined && humidity !== undefined
		) ?? measures.find(({ temperature }) => temperature !== undefined);
	if (best?.temperature === undefined) return [];
	const lines = [describe({ capability: 'temperature', value: best.temperature })];
	if (best.humidity !== undefined) {
		lines.push(describe({ capability: 'humidity', value: best.humidity }));
	}
	return lines;
}
