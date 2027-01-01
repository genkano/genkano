import { amount, describe, lastPress, readingText } from './format';
import { t } from './i18n';
import { said } from './i18n/phrases';
import type { LiveHome } from './live';
import type { Capability, Control, Device, State } from './model';

/**
 * Ce qui commande l'appareil : sans cela, autant le masquer en entier. Le serveur refuse
 * aussi de le masquer, d'après la même liste, dans `crates/server/src/details.rs`.
 */
type Essential =
	| 'power'
	| 'brightness'
	| 'cover_position'
	| 'target_temperature'
	| 'lock'
	| 'playing'
	| 'volume'
	| 'vacuum';

/** Les informations qui peuvent se masquer, dans l'ordre où elles se proposent. */
const NAMES: Record<Exclude<Capability, Essential>, string> = {
	temperature: t('Température'),
	humidity: t('Humidité'),
	consumption: t('Consommation'),
	heating: t('Chauffe ou non'),
	heating_mode: t('Mode de chauffage'),
	color_temperature: t('Blanc'),
	color: t('Couleur'),
	occupancy: t('Présence'),
	contact: t('Ouverture'),
	illuminance: t('Clarté'),
	smoke: t('Fumée'),
	carbon_monoxide: t('Monoxyde de carbone'),
	water_leak: t('Fuite d’eau'),
	lock_jammed: t('Pêne bloqué'),
	battery: t('Pile')
};

/** Le nom du dernier appui, à côté de celui des capacités. */
const ACTION = 'action';
const controlKey = ({ id }: Control) => `control:${id}`;

const seen = ({ concealed }: Device, key: string) => !concealed?.includes(key);

/** L'appareil sans ce qu'un administrateur ne veut pas en voir. */
export function pared(device: Device): Device {
	if (!device.concealed?.length) return device;
	const controls = device.controls?.filter((control) => seen(device, controlKey(control)));
	return {
		...device,
		capabilities: device.capabilities.filter((capability) => seen(device, capability)),
		controls: controls?.length ? controls : undefined
	};
}

/** Les valeurs à montrer d'un appareil. */
export const statesOf = ({ states }: Pick<LiveHome, 'states'>, device: Device) =>
	(states[device.id] ?? []).filter(({ capability }) => seen(device, capability));

/** Le dernier appui à montrer. */
export const pressOf = ({ actions }: Pick<LiveHome, 'actions'>, device: Device) =>
	seen(device, ACTION) ? actions[device.id] : undefined;

export interface Detail {
	key: string;
	name: string;
	/** Ce que l'appareil dit en ce moment, s'il l'a dit. */
	value?: string;
	shown: boolean;
}

/** Une valeur à côté de son nom : « 51 % » plutôt que « Humidité 51 % ». */
const textOfState = (state: State) =>
	state.capability === 'humidity' || state.capability === 'battery'
		? amount('humidity', state.value)
		: describe(state);

function textOf(control: Control): string | undefined {
	const { kind, value } = control;
	if (value === null || value === undefined || typeof value === 'boolean') return undefined;
	if (typeof value === 'number') return readingText(control, value);
	const option =
		kind === 'choice' ? control.options.find((option) => option.value === value) : undefined;
	return said(option?.label ?? value);
}

/** Tout ce qui peut se masquer d'un appareil entier, tel que `live` le donne. */
export function detailsOf(live: LiveHome, device: Device): Detail[] {
	const states = live.states[device.id] ?? [];
	const press = live.actions[device.id];
	const measured = (Object.keys(NAMES) as (keyof typeof NAMES)[])
		.filter((capability) => device.capabilities.includes(capability))
		.map((capability) => {
			const state = states.find((state) => state.capability === capability);
			return { key: capability, name: NAMES[capability], value: state && textOfState(state) };
		});
	const pressed =
		press || device.actions?.length
			? [{ key: ACTION, name: t('Dernier appui'), value: press && lastPress(press) }]
			: [];
	const controls = (device.controls ?? []).map((control) => ({
		key: controlKey(control),
		name: said(control.name),
		value: textOf(control)
	}));
	return [...measured, ...pressed, ...controls].map((detail) => ({
		...detail,
		shown: seen(device, detail.key)
	}));
}

/** La nouvelle liste à donner au serveur. Un réglage absent en ce moment y reste. */
export function concealedAfter(device: Device, key: string, shown: boolean): string[] {
	const others = (device.concealed ?? []).filter((one) => one !== key);
	return shown ? others : [...others, key];
}
