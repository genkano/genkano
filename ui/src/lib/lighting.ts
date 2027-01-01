import { t } from './i18n';
import { isOn, numberOf, shownOf, type LiveHome } from './live';
import type { Position, Rect } from './model';

export interface Lamp {
	id: string;
	name: string;
	room: string;
	position: Position;
	on: boolean;
	/** Luminosité réglée, de 0 à 100, gardée quand la lampe est éteinte. */
	brightness: number;
	available: boolean;
	/** Une commande attend la confirmation de la lampe. */
	busy: boolean;
}

/** Les lampes posées sur le plan : ce qui s'allume et se tamise. */
export function lampsOf(live: LiveHome): Lamp[] {
	const busy = new Set(Object.values(live.pending));
	return shownOf(live).flatMap(({ id, name, placement, capabilities }) => {
		if (!placement || !capabilities.includes('power') || !capabilities.includes('brightness')) {
			return [];
		}
		return {
			id,
			name,
			room: placement.room,
			position: placement.position,
			on: isOn(live, id),
			brightness: numberOf(live, id, 'brightness') ?? 0,
			available: !live.unavailable.includes(id),
			busy: busy.has(id)
		};
	});
}

/** La lumière d'une pièce, de 0 à 100 : la moyenne de ses lampes allumées. */
export function roomLight(lamps: Lamp[]): number {
	const on = lamps.filter((lamp) => lamp.on);
	if (on.length === 0) return 0;
	return Math.round(on.reduce((sum, lamp) => sum + lamp.brightness, 0) / on.length);
}

/** Le nombre de pièces où au moins une lampe est allumée. */
export function litRooms(live: LiveHome): number {
	return new Set(
		lampsOf(live)
			.filter((lamp) => lamp.on && lamp.brightness > 0)
			.map((lamp) => lamp.room)
	).size;
}

/** Part minimale de lumière dans une pièce allumée, pour garder son nom lisible. */
export const MIN_LIGHT_SHARE = 75;

/** Part de la couleur lumière dans le fond de la pièce, en pourcentage. */
export function lightShare(light: number): number {
	return light === 0 ? 0 : MIN_LIGHT_SHARE + (light * (100 - MIN_LIGHT_SHARE)) / 100;
}

/** Portée du halo d'une lampe, selon sa luminosité et la taille de la pièce. */
export function glowRadius(area: Rect, lamp: Lamp): number {
	return lamp.on ? Math.max(area.width, area.length) * (0.25 + lamp.brightness / 250) : 0;
}

/** Résumé en une phrase de l'éclairage de la maison. */
export function summary(litRooms: number): string {
	if (litRooms === 0) return t('Tout est éteint');
	return litRooms === 1 ? t('1 pièce allumée') : t('{litRooms} pièces allumées', { litRooms });
}
