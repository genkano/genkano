import { colorName } from './color';
import { HOUR, LOCALE, t } from './i18n';
import { said } from './i18n/phrases';
import type {
	Control,
	HeatingMode,
	LastAction,
	MeasureCapability,
	State,
	Unit,
	Vacuum
} from './model';

const decimal = new Intl.NumberFormat(LOCALE, {
	minimumFractionDigits: 1,
	maximumFractionDigits: 1
});

const whole = new Intl.NumberFormat(LOCALE, { maximumFractionDigits: 0 });
const short = new Intl.NumberFormat(LOCALE, { maximumFractionDigits: 1 });

/** Un nombre réglé par une extension, avec son unité : 215 donne « 21,5 min ». */
export function readingText(control: Control, value: number): string {
	if (control.kind !== 'number') return String(value);
	const { decimals, unit } = control;
	const digits = { minimumFractionDigits: decimals, maximumFractionDigits: decimals };
	const text = new Intl.NumberFormat(LOCALE, digits).format(value / 10 ** decimals);
	return unit ? `${text}\u00a0${said(unit)}` : text;
}

/** L'unité de chaque mesure gardée dans l'historique. */
export const UNITS: Record<MeasureCapability, Unit> = {
	temperature: 'temperature',
	humidity: 'humidity',
	consumption: 'power'
};

/** Une valeur et son unité, par exemple « 48 % ». */
export function amount(unit: Unit, value: number): string {
	switch (unit) {
		case 'temperature':
			return `${decimal.format(value / 10)} °C`;
		case 'humidity':
			return t('{value} %', { value });
		case 'power':
			return `${whole.format(value)} W`;
		case 'energy':
			return energy(value);
	}
}

/** Une énergie avec trois chiffres au plus d'utiles, par exemple « 8,2 kWh ». */
function energy(joules: number): string {
	const hours = joules / 3600;
	if (hours < 999.5) return `${whole.format(hours)}\u00a0Wh`;
	return `${(hours < 99_950 ? short : whole).format(hours / 1000)}\u00a0kWh`;
}

export const MODES: Record<HeatingMode, string> = {
	off: t('Arrêt'),
	auto: t('Auto'),
	heat: t('Manuel')
};

export const VACUUMS: Record<Vacuum, string> = {
	docked: t('Sur sa base'),
	cleaning: t('Nettoie'),
	paused: t('À l’arrêt'),
	returning: t('Rentre à sa base'),
	stuck: t('A besoin d’aide')
};

/** Une valeur en quelques mots, par exemple « 21,4 °C ». */
export function describe(state: State): string {
	switch (state.capability) {
		case 'power':
			return state.value ? t('Allumé') : t('Éteint');
		case 'lock':
			return state.value ? t('Verrouillé') : t('Déverrouillé');
		case 'lock_jammed':
			return state.value ? t('Pêne bloqué') : t('Pêne libre');
		case 'heating':
			return state.value ? t('Chauffe') : t('Au repos');
		case 'heating_mode':
			return MODES[state.value];
		case 'vacuum':
			return VACUUMS[state.value];
		case 'smoke':
			return state.value ? t('Fumée détectée') : t('Pas de fumée');
		case 'carbon_monoxide':
			return state.value ? t('Monoxyde de carbone détecté') : t('Pas de monoxyde de carbone');
		case 'water_leak':
			return state.value ? t('Fuite d’eau détectée') : t('Pas de fuite');
		case 'illuminance':
			return `${state.value} lux`;
		case 'occupancy':
			return state.value ? t('Présence') : t('Personne');
		case 'contact':
			return state.value ? t('Ouvert') : t('Fermé');
		case 'brightness':
			return t('Luminosité {value} %', { value: state.value });
		case 'color_temperature':
			return t('Blanc {value} K', { value: Math.round(1_000_000 / state.value / 100) * 100 });
		case 'color':
			return t('Couleur : {name}', { name: colorName(state.value).toLowerCase() });
		case 'cover_position':
			return t('Ouvert à {value} %', { value: state.value });
		case 'target_temperature':
			return t('Consigne {value} °C', { value: decimal.format(state.value / 10) });
		case 'temperature':
		case 'consumption':
			return amount(UNITS[state.capability], state.value);
		case 'humidity':
			return t('Humidité {amount}', { amount: amount('humidity', state.value) });
		case 'playing':
			return state.value ? t('En lecture') : t('En pause');
		case 'volume':
			return t('Volume {value} %', { value: state.value });
		case 'battery':
			return t('Pile {value} %', { value: state.value });
	}
}

/** Les mots courants des actions de Zigbee2MQTT. */
const GESTURES: Record<string, string> = {
	single: t('appui simple'),
	double: t('appui double'),
	triple: t('appui triple'),
	quadruple: t('appui quadruple'),
	many: t('appuis multiples'),
	hold: t('appui long'),
	long: t('appui long'),
	press: t('appui'),
	release: t('relâché'),
	on: t('marche'),
	off: t('arrêt'),
	toggle: t('bascule'),
	up: t('plus'),
	down: t('moins'),
	left: t('gauche'),
	right: t('droite'),
	open: t('ouvrir'),
	close: t('fermer'),
	stop: t('fin'),
	brightness: t('luminosité'),
	color: t('couleur'),
	temperature: t('température'),
	arrow: t('flèche'),
	button: t('bouton'),
	recall: t('scène'),
	shake: t('secoué')
};
/** Des mots sans intérêt pour la personne. */
const SILENT = ['move', 'step', 'click'];

/** Une action en français, par exemple « Bouton 1, appui double » pour `1_double`. */
export function gesture(action: string): string {
	const words = action
		.split('_')
		.filter((word) => word && !SILENT.includes(word))
		.map((word) => GESTURES[word] ?? word);
	if (/^\d+$/.test(words[0] ?? '') && words.length > 1)
		words[0] = t('bouton {value},', { value: words[0] });
	const text = words.join(' ') || action;
	return text.charAt(0).toUpperCase() + text.slice(1);
}

const time = new Intl.DateTimeFormat(LOCALE, { hour: HOUR, minute: '2-digit' });
const day = new Intl.DateTimeFormat(LOCALE, { day: 'numeric', month: 'long' });

const isToday = (at: Date, now: Date) => at.toDateString() === now.toDateString();

/** Une heure, avec le jour si ce n'est pas aujourd'hui. */
export function moment(at_ms: number, now: Date): string {
	const at = new Date(at_ms);
	return isToday(at, now)
		? time.format(at)
		: t('le {value} à {value2}', { value: day.format(at), value2: time.format(at) });
}

/** Le dernier appui, avec le jour s'il ne date pas d'aujourd'hui. */
export function lastPress({ at_ms, action }: LastAction, now = new Date()): string {
	const at = moment(at_ms, now);
	return `${gesture(action)}, ${isToday(new Date(at_ms), now) ? t('à {at}', { at }) : at}`;
}

const dated = new Intl.DateTimeFormat(LOCALE, {
	weekday: 'long',
	day: 'numeric',
	month: 'long',
	year: 'numeric'
});

/** Une date complète, par exemple « mardi 29 décembre 2026 à 03:00 ». */
export function longMoment(at_ms: number): string {
	return t('{value} à {value2}', { value: dated.format(at_ms), value2: time.format(at_ms) });
}

/** La taille d'un fichier, par exemple « 12,4 Mo ». */
export function fileSize(bytes: number): string {
	const kilo = bytes / 1000;
	if (kilo < 999.5) return t('{value}\u00a0ko', { value: Math.max(1, Math.round(kilo)) });
	return t('{value}\u00a0Mo', { value: decimal.format(kilo / 1000) });
}
