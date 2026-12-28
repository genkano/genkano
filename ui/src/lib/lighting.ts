import type { Position, Snapshot } from './model';

export interface Lamp {
	id: string;
	name: string;
	room: string;
	position: Position;
	on: boolean;
	/** Luminosité réglée, de 0 à 100, gardée quand la lampe est éteinte. */
	brightness: number;
}

/** Les lampes posées sur le plan : ce qui s'allume et se tamise. */
export function lampsOf({ home, states }: Snapshot): Lamp[] {
	return home.devices.flatMap(({ id, name, placement, capabilities }) => {
		if (!placement || !capabilities.includes('power') || !capabilities.includes('brightness')) {
			return [];
		}
		const lamp: Lamp = {
			id,
			name,
			room: placement.room,
			position: placement.position,
			on: false,
			brightness: 0
		};
		for (const state of states[id] ?? []) {
			if (state.capability === 'power') lamp.on = state.value;
			if (state.capability === 'brightness') lamp.brightness = state.value;
		}
		return [lamp];
	});
}

/** La lumière d'une pièce, de 0 à 100 : la moyenne de ses lampes allumées. */
export function roomLight(lamps: Lamp[]): number {
	const on = lamps.filter((lamp) => lamp.on);
	if (on.length === 0) return 0;
	return Math.round(on.reduce((sum, lamp) => sum + lamp.brightness, 0) / on.length);
}

/** Part minimale de lumière dans une pièce allumée, pour garder son nom lisible. */
export const MIN_LIGHT_SHARE = 70;

/** Part de la couleur lumière dans le fond de la pièce, en pourcentage. */
export function lightShare(light: number): number {
	return light === 0 ? 0 : MIN_LIGHT_SHARE + (light * (100 - MIN_LIGHT_SHARE)) / 100;
}

/** Résumé en une phrase de l'éclairage de la maison. */
export function summary(litRooms: number): string {
	if (litRooms === 0) return 'Tout est éteint';
	return litRooms === 1 ? '1 pièce allumée' : `${litRooms} pièces allumées`;
}
