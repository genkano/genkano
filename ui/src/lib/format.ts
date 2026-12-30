import type { HeatingMode, LastAction, MeasureCapability, State, Unit } from './model';

const decimal = new Intl.NumberFormat('fr', {
	minimumFractionDigits: 1,
	maximumFractionDigits: 1
});

const whole = new Intl.NumberFormat('fr', { maximumFractionDigits: 0 });
const short = new Intl.NumberFormat('fr', { maximumFractionDigits: 1 });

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
			return `${value} %`;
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
	off: 'Arrêt',
	auto: 'Auto',
	heat: 'Manuel'
};

/** Une valeur en quelques mots, par exemple « 21,4 °C ». */
export function describe(state: State): string {
	switch (state.capability) {
		case 'power':
			return state.value ? 'Allumé' : 'Éteint';
		case 'lock':
			return state.value ? 'Verrouillé' : 'Déverrouillé';
		case 'lock_jammed':
			return state.value ? 'Pêne bloqué' : 'Pêne libre';
		case 'heating':
			return state.value ? 'Chauffe' : 'Au repos';
		case 'heating_mode':
			return MODES[state.value];
		case 'smoke':
			return state.value ? 'Fumée détectée' : 'Pas de fumée';
		case 'carbon_monoxide':
			return state.value ? 'Monoxyde de carbone détecté' : 'Pas de monoxyde de carbone';
		case 'water_leak':
			return state.value ? 'Fuite d’eau détectée' : 'Pas de fuite';
		case 'illuminance':
			return `${state.value} lux`;
		case 'occupancy':
			return state.value ? 'Présence' : 'Personne';
		case 'contact':
			return state.value ? 'Ouvert' : 'Fermé';
		case 'brightness':
			return `Luminosité ${state.value} %`;
		case 'color_temperature':
			return `Blanc ${Math.round(1_000_000 / state.value / 100) * 100} K`;
		case 'cover_position':
			return `Ouvert à ${state.value} %`;
		case 'target_temperature':
			return `Consigne ${decimal.format(state.value / 10)} °C`;
		case 'temperature':
		case 'consumption':
			return amount(UNITS[state.capability], state.value);
		case 'humidity':
			return `Humidité ${amount('humidity', state.value)}`;
		case 'battery':
			return `Pile ${state.value} %`;
	}
}

/** Les mots courants des actions de Zigbee2MQTT. */
const GESTURES: Record<string, string> = {
	single: 'appui simple',
	double: 'appui double',
	triple: 'appui triple',
	quadruple: 'appui quadruple',
	many: 'appuis multiples',
	hold: 'appui long',
	long: 'appui long',
	press: 'appui',
	release: 'relâché',
	on: 'marche',
	off: 'arrêt',
	toggle: 'bascule',
	up: 'plus',
	down: 'moins',
	left: 'gauche',
	right: 'droite',
	open: 'ouvrir',
	close: 'fermer',
	stop: 'fin',
	brightness: 'luminosité',
	color: 'couleur',
	temperature: 'température',
	arrow: 'flèche',
	button: 'bouton',
	recall: 'scène',
	shake: 'secoué'
};
/** Des mots sans intérêt pour la personne. */
const SILENT = ['move', 'step', 'click'];

/** Une action en français, par exemple « Bouton 1, appui double » pour `1_double`. */
export function gesture(action: string): string {
	const words = action
		.split('_')
		.filter((word) => word && !SILENT.includes(word))
		.map((word) => GESTURES[word] ?? word);
	if (/^\d+$/.test(words[0] ?? '') && words.length > 1) words[0] = `bouton ${words[0]},`;
	const text = words.join(' ') || action;
	return text.charAt(0).toUpperCase() + text.slice(1);
}

const time = new Intl.DateTimeFormat('fr', { hour: '2-digit', minute: '2-digit' });
const day = new Intl.DateTimeFormat('fr', { day: 'numeric', month: 'long' });

/** Une heure, avec le jour si ce n'est pas aujourd'hui. */
export function moment(at_ms: number, now: Date): string {
	const at = new Date(at_ms);
	const today = at.toDateString() === now.toDateString();
	return today ? time.format(at) : `le ${day.format(at)} à ${time.format(at)}`;
}

/** Le dernier appui, avec le jour s'il ne date pas d'aujourd'hui. */
export function lastPress({ at_ms, action }: LastAction, now = new Date()): string {
	const at = moment(at_ms, now);
	return `${gesture(action)}, ${at.startsWith('le') ? at : `à ${at}`}`;
}

const dated = new Intl.DateTimeFormat('fr', {
	weekday: 'long',
	day: 'numeric',
	month: 'long',
	year: 'numeric'
});

/** Une date complète, par exemple « mardi 29 décembre 2026 à 03:00 ». */
export function longMoment(at_ms: number): string {
	return `${dated.format(at_ms)} à ${time.format(at_ms)}`;
}

/** La taille d'un fichier, par exemple « 12,4 Mo ». */
export function fileSize(bytes: number): string {
	const kilo = bytes / 1000;
	if (kilo < 999.5) return `${Math.max(1, Math.round(kilo))}\u00a0ko`;
	return `${decimal.format(kilo / 1000)}\u00a0Mo`;
}
