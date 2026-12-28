import type { NumberCapability } from './model';

/** Un nombre du modèle, tel qu'une personne l'écrit. */
export interface Quantity {
	/** Avec son article, par exemple « une température ». */
	noun: string;
	unit: string;
	min: number;
	max: number;
	step: number;
	/** Valeur proposée au départ, dans l'unité affichée. */
	usual: number;
	/** Du modèle vers l'affichage. */
	show: (raw: number) => number;
	/** De l'affichage vers le modèle. */
	read: (shown: number) => number;
}

const same = { show: (raw: number) => raw, read: Math.round };
const tenths = {
	show: (raw: number) => raw / 10,
	read: (shown: number) => Math.round(shown * 10)
};
const percent = { unit: '%', min: 0, max: 100, step: 1, ...same };

export const QUANTITIES: Record<NumberCapability, Quantity> = {
	brightness: { noun: 'une luminosité', usual: 50, ...percent },
	color_temperature: {
		noun: 'un blanc',
		unit: 'K',
		min: 2000,
		max: 6500,
		step: 100,
		usual: 2700,
		// Le modèle compte en mireds, qui diminuent quand les kelvins augmentent.
		show: (raw) => Math.round(1_000_000 / raw / 100) * 100,
		read: (shown) => Math.round(1_000_000 / shown)
	},
	cover_position: { noun: 'une ouverture', usual: 50, ...percent },
	target_temperature: {
		noun: 'une consigne',
		unit: '°C',
		min: 5,
		max: 35,
		step: 0.5,
		usual: 20,
		...tenths
	},
	temperature: {
		noun: 'une température',
		unit: '°C',
		min: -50,
		max: 100,
		step: 0.1,
		usual: 20,
		...tenths
	},
	humidity: { noun: 'une humidité', ...percent, usual: 60 },
	illuminance: {
		noun: 'un éclairement',
		unit: 'lux',
		min: 0,
		max: 200_000,
		step: 1,
		usual: 100,
		...same
	},
	consumption: {
		noun: 'une consommation',
		unit: 'W',
		min: 0,
		max: 20_000,
		step: 1,
		usual: 100,
		...same
	},
	battery: { noun: 'une pile', ...percent, usual: 15 }
};

const number = new Intl.NumberFormat('fr', { maximumFractionDigits: 1 });

/** Par exemple « 21,5 °C ». L'unité ne quitte pas son nombre en fin de ligne. */
export function written(capability: NumberCapability, raw: number): string {
	const { show, unit } = QUANTITIES[capability];
	return `${number.format(show(raw))}\u00a0${unit}`;
}
