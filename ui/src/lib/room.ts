import { t } from './i18n';
import type { IconName } from './components/Icon.svelte';
import { describe, lastPress } from './format';
import { isOn, numberOf, switchOf, type LiveHome } from './live';
import type { Capability, Device, State } from './model';

/** Ce qui se commande, et son icône, du plus courant au plus rare. */
const CONTROLS: [Capability, IconName][] = [
	['brightness', 'lamp'],
	['cover_position', 'cover'],
	['target_temperature', 'heating'],
	['lock', 'lock'],
	['volume', 'media'],
	['playing', 'media'],
	['power', 'plug']
];

/** L'icône d'un appareil qui se commande, ou `undefined` pour un capteur. */
export function controlIcon(device: Device): IconName | undefined {
	return CONTROLS.find(([capability]) => device.capabilities.includes(capability))?.[1];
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

/** L'appareil est ouvert, allumé, chauffe, joue ou est déverrouillé : son icône s'éclaire. */
export function isActive(live: LiveHome, device: Device): boolean {
	if (device.capabilities.includes('power')) return isOn(live, device.id);
	return (
		(numberOf(live, device.id, 'cover_position') ?? 0) > 0 ||
		switchOf(live, device.id, 'heating') === true ||
		switchOf(live, device.id, 'lock') === false ||
		switchOf(live, device.id, 'playing') === true
	);
}

/** Les valeurs d'un appareil en une ligne. */
export function valuesOf(live: LiveHome, device: Device): string {
	if (live.unavailable.includes(device.id)) return t('Injoignable');
	const press = live.actions[device.id];
	const values = (live.states[device.id] ?? []).filter((state) => !isQuiet(state)).map(describe);
	const text = [...(press ? [lastPress(press)] : []), ...values].join(', ');
	return bound(text) || t('Aucune valeur reçue');
}

/** Une unité ne quitte pas son nombre en fin de ligne. */
export function bound(text: string): string {
	return text.replace(/(?<=\d) (?=[°%WK]|lux)/g, '\u00a0');
}

/** La température et l'humidité d'une pièce, d'abord selon un capteur de climat. */
export function climateOf(live: LiveHome, devices: Device[]): string[] {
	const measures = devices
		.filter(({ id }) => !live.unavailable.includes(id))
		.map(({ id }) => ({
			temperature: numberOf(live, id, 'temperature'),
			humidity: numberOf(live, id, 'humidity')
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
