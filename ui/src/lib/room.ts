import type { IconName } from './components/Icon.svelte';
import { describe } from './format';
import { isOn, numberOf, type LiveHome } from './live';
import type { Capability, Device } from './model';

/** Ce qui se commande, et son icône, du plus courant au plus rare. */
const CONTROLS: [Capability, IconName][] = [
	['brightness', 'lamp'],
	['cover_position', 'cover'],
	['target_temperature', 'heating'],
	['lock', 'lock'],
	['power', 'plug']
];

/** L'icône d'un appareil qui se commande, ou `undefined` pour un capteur. */
export function controlIcon(device: Device): IconName | undefined {
	return CONTROLS.find(([capability]) => device.capabilities.includes(capability))?.[1];
}

/** L'appareil est ouvert, allumé ou déverrouillé : son icône s'éclaire. */
export function isActive(live: LiveHome, device: Device): boolean {
	if (device.capabilities.includes('power')) return isOn(live, device.id);
	return (numberOf(live, device.id, 'cover_position') ?? 0) > 0;
}

/** Les valeurs d'un appareil en une ligne. */
export function valuesOf(live: LiveHome, device: Device): string {
	if (live.unavailable.includes(device.id)) return 'Injoignable';
	return (live.states[device.id] ?? []).map(describe).join(', ') || 'Aucune valeur reçue';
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
