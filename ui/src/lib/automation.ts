import { COLORS, colorKey, colorName } from './color';
import { several, t } from './i18n';
import { gesture, MODES } from './format';
import { colorOf, numberOf, switchOf, type LiveHome } from './live';
import type {
	Action,
	Automation,
	Capability,
	Color,
	Command,
	Condition,
	Day,
	Device,
	Mode,
	NumberCapability,
	Order,
	Scene,
	Snapshot,
	State,
	SunEvent,
	SwitchCapability,
	Test,
	Trigger,
	Vacuum
} from './model';
import { QUANTITIES, written } from './quantity';

type Home = Snapshot['home'];

/** Ce que dit un agent IA avant d'appliquer une scène qui ouvre une serrure. */
export function unlocking({ name, commands }: Scene): string | undefined {
	return commands.some((order) => order.command === 'set_lock' && !order.value)
		? t('Appliquer « {name} », qui déverrouille une porte.', { name })
		: undefined;
}

/** De quoi nommer ce qu'une phrase cite. */
export interface Names {
	home: Home;
	scenes: ({ id: number } & Scene)[];
}

/** Un choix proposé à la place d'un mot de la phrase. */
export interface Choice<T> {
	key: string;
	label: string;
	value: T;
}

/** « se passe » pour un déclencheur, « est vrai » pour une condition. */
type Tense = 'happens' | 'holds';

/** Accordés avec aucun nom : le genre d'un appareil n'est pas connu. */
const SWITCHES: Record<
	SwitchCapability,
	Record<'true' | 'false', [happens: string, holds: string]>
> = {
	power: { true: [t('s’allume'), t('est en marche')], false: [t('s’éteint'), t('est à l’arrêt')] },
	lock: {
		true: [t('se verrouille'), t('a le verrou fermé')],
		false: [t('se déverrouille'), t('a le verrou ouvert')]
	},
	lock_jammed: {
		true: [t('se bloque'), t('a le pêne bloqué')],
		false: [t('se débloque'), t('a le pêne libre')]
	},
	heating: {
		true: [t('se met à chauffer'), t('chauffe')],
		false: [t('cesse de chauffer'), t('ne chauffe pas')]
	},
	occupancy: {
		true: [t('détecte quelqu’un'), t('détecte quelqu’un')],
		false: [t('ne détecte plus personne'), t('ne détecte personne')]
	},
	contact: {
		true: [t('signale une ouverture'), t('signale une ouverture')],
		false: [t('signale une fermeture'), t('signale une fermeture')]
	},
	smoke: {
		true: [t('détecte de la fumée'), t('détecte de la fumée')],
		false: [t('ne détecte plus de fumée'), t('ne détecte pas de fumée')]
	},
	carbon_monoxide: {
		true: [t('détecte du monoxyde de carbone'), t('détecte du monoxyde de carbone')],
		false: [t('ne détecte plus de monoxyde de carbone'), t('ne détecte pas de monoxyde de carbone')]
	},
	water_leak: {
		true: [t('détecte une fuite d’eau'), t('détecte une fuite d’eau')],
		false: [t('ne détecte plus de fuite d’eau'), t('ne détecte pas de fuite d’eau')]
	},
	playing: {
		true: [t('commence une lecture'), t('est en lecture')],
		false: [t('cesse la lecture'), t('ne lit rien')]
	}
};

const VACUUM_WORDS: Record<Vacuum, [happens: string, holds: string]> = {
	docked: [t('arrive à sa base'), t('est à sa base')],
	cleaning: [t('commence à nettoyer'), t('nettoie')],
	paused: [t('s’arrête hors de sa base'), t('est à l’arrêt hors de sa base')],
	returning: [t('prend le chemin de sa base'), t('rentre à sa base')],
	stuck: [t('demande de l’aide'), t('attend de l’aide')]
};

const VACUUM_ORDERS = {
	clean: t('lancer le ménage de'),
	pause: t('mettre en pause'),
	dock: t('renvoyer à sa base')
};

export function isNumber(state: State): state is Extract<State, { capability: NumberCapability }> {
	return state.capability in QUANTITIES;
}

function isSwitch(capability: Capability): capability is SwitchCapability {
	return capability in SWITCHES;
}

/** Les mots d'un test, sans son nombre : « atteint une température de plus de ». */
function testWords(test: Test, tense: Tense): string {
	if (test.capability === 'heating_mode') {
		const mode = MODES[test.value].toLowerCase();
		return tense === 'happens'
			? t('passe en mode {mode}', { mode })
			: t('est en mode {mode}', { mode });
	}
	if (test.capability === 'vacuum') return VACUUM_WORDS[test.value][tense === 'happens' ? 0 : 1];
	// Le serveur refuse un test sur une couleur.
	if (test.capability === 'color') return t('change de couleur');
	if (!isNumber(test)) {
		return SWITCHES[test.capability][test.value ? 'true' : 'false'][tense === 'happens' ? 0 : 1];
	}
	const { noun } = QUANTITIES[test.capability];
	const verb = tense === 'happens' ? t('atteint') : t('a|has');
	if (test.comparison === 'equal') return t('{verb} {noun} de', { verb, noun });
	// Plus de mireds, donc moins de kelvins.
	const more = (test.comparison === 'above') !== (test.capability === 'color_temperature');
	return more
		? t('{verb} {noun} de plus de', { verb, noun })
		: t('{verb} {noun} de moins de', { verb, noun });
}

/** Reconnaît un test sans regarder son nombre. */
export function testKey(test: Test): string {
	const value = isNumber(test) ? '' : `:${test.value}`;
	return `${test.capability}:${test.comparison}${value}`;
}

function choice<T>(key: string, label: string, value: T): Choice<T> {
	return { key, label, value };
}

/** Les tests qui ont un sens pour cet appareil. */
export function testsOf(device: Device, tense: Tense): Choice<Test>[] {
	const tests = device.capabilities.flatMap((capability): Test[] => {
		if (capability === 'heating_mode') {
			const modes = device.thermostat?.modes ?? [];
			return modes.map((value) => ({ comparison: 'equal', capability, value }));
		}
		if (capability === 'vacuum') {
			const all = Object.keys(VACUUM_WORDS) as Vacuum[];
			return all.map((value) => ({ comparison: 'equal', capability, value }));
		}
		if (isSwitch(capability)) {
			return [true, false].map((value) => ({ comparison: 'equal', capability, value }));
		}
		// Aucun seuil n'a de sens pour une couleur.
		if (capability === 'color') return [];
		const { read, usual } = QUANTITIES[capability];
		const comparisons = ['above', 'below'] as const;
		return comparisons.map((comparison) => ({ comparison, capability, value: read(usual) }));
	});
	return tests.map((test) => choice(testKey(test), testWords(test, tense), test));
}

type DeviceTrigger = Extract<Trigger, { device: string }>;

export function triggerKey(trigger: DeviceTrigger): string {
	switch (trigger.on) {
		case 'state':
			return testKey(trigger.test);
		case 'action':
			return `action:${trigger.action}`;
		case 'availability':
			return `available:${trigger.available}`;
	}
}

function triggerWords(trigger: DeviceTrigger): string {
	switch (trigger.on) {
		case 'state':
			return testWords(trigger.test, 'happens');
		case 'action':
			return t('reçoit « {gesture} »', { gesture: gesture(trigger.action) });
		case 'availability':
			return trigger.available ? t('répond de nouveau') : t('ne répond plus');
	}
}

/** Tout ce que cet appareil peut déclencher. */
export function triggersOf(device: Device): Choice<DeviceTrigger>[] {
	const triggers: DeviceTrigger[] = [
		...(device.actions ?? []).map((action) => ({
			on: 'action' as const,
			device: device.id,
			action
		})),
		...testsOf(device, 'happens').map(({ value: test }) => ({
			on: 'state' as const,
			device: device.id,
			test
		})),
		...[false, true].map((available) => ({
			on: 'availability' as const,
			device: device.id,
			available
		}))
	];
	return triggers.map((trigger) => choice(triggerKey(trigger), triggerWords(trigger), trigger));
}

const VERBS = {
	set_brightness: t('régler la luminosité de'),
	set_color_temperature: t('régler le blanc de'),
	set_color: t('régler la couleur de'),
	set_cover_position: t('régler l’ouverture de'),
	set_target_temperature: t('régler la consigne de'),
	set_volume: t('régler le volume de')
};

function commandWords(command: Command): string {
	switch (command.command) {
		case 'set_power':
			return command.value ? t('allumer') : t('éteindre');
		case 'set_lock':
			return command.value ? t('verrouiller') : t('déverrouiller');
		case 'set_playing':
			return command.value ? t('reprendre la lecture de') : t('mettre en pause');
		case 'set_heating_mode':
			return t('mettre en mode {value}', { value: MODES[command.value].toLowerCase() });
		case 'set_vacuum':
			return VACUUM_ORDERS[command.value];
		default:
			return VERBS[command.command];
	}
}

/** La valeur réglée par une commande, si c'est un nombre. */
export function commandNumber(
	command: Command
): { capability: NumberCapability; value: number } | null {
	if (typeof command.value !== 'number') return null;
	return {
		capability: command.command.slice('set_'.length) as NumberCapability,
		value: command.value
	};
}

export function commandKey(command: Command): string {
	return typeof command.value === 'number' || typeof command.value === 'object'
		? command.command
		: `${command.command}:${command.value}`;
}

/** Les commandes que cet appareil accepte. */
export function commandsOf(device: Device): Choice<Command>[] {
	const commands = device.capabilities.flatMap((capability): Command[] => {
		switch (capability) {
			case 'power':
				return [true, false].map((value) => ({ command: 'set_power', value }));
			case 'lock':
				return [true, false].map((value) => ({ command: 'set_lock', value }));
			case 'playing':
				return [true, false].map((value) => ({ command: 'set_playing', value }));
			case 'heating_mode':
				return (device.thermostat?.modes ?? []).map((value) => ({
					command: 'set_heating_mode',
					value
				}));
			case 'vacuum':
				return (['clean', 'pause', 'dock'] as const).map((value) => ({
					command: 'set_vacuum',
					value
				}));
			case 'color':
				return [{ command: 'set_color', value: COLORS[0].color }];
			case 'brightness':
			case 'color_temperature':
			case 'cover_position':
			case 'target_temperature':
			case 'volume': {
				const { read, usual } = QUANTITIES[capability];
				return [{ command: `set_${capability}`, value: read(usual) }];
			}
			default:
				return [];
		}
	});
	return commands.map((command) => choice(commandKey(command), commandWords(command), command));
}

/** « Plafonnier (Salon) », ou « un appareil absent ». */
export function deviceName(home: Home, id: string): string {
	const device = home.devices.find((known) => known.id === id);
	if (!device) return id ? t('un appareil absent') : t('un appareil');
	const room = roomName(home, device);
	return room ? `${device.name} (${room})` : device.name;
}

export function roomName(home: Home, { placement }: Device): string | undefined {
	const rooms = home.floors.flatMap((floor) => floor.rooms);
	return rooms.find((room) => room.id === placement?.room)?.name;
}

export const UNITS = [
	{ seconds: 3600, one: t('heure'), many: t('heures') },
	{ seconds: 60, one: t('minute'), many: t('minutes') },
	{ seconds: 1, one: t('seconde'), many: t('secondes') }
];

/** La plus grande unité qui tombe juste. */
export function unitOf(seconds: number) {
	return UNITS.find((unit) => seconds % unit.seconds === 0) ?? UNITS[2];
}

function duration(seconds: number): string {
	const unit = unitOf(seconds);
	const count = seconds / unit.seconds;
	return `${count}\u00a0${several(count) ? unit.many : unit.one}`;
}

export const DAYS: [Day, string][] = [
	['monday', t('lundi')],
	['tuesday', t('mardi')],
	['wednesday', t('mercredi')],
	['thursday', t('jeudi')],
	['friday', t('vendredi')],
	['saturday', t('samedi')],
	['sunday', t('dimanche')]
];

/** « en semaine », ou rien si tous les jours comptent. */
export function daysWords(days: Day[] = []): string {
	const chosen = DAYS.map(([day]) => days.includes(day));
	const pattern = chosen.map(Number).join('');
	if (pattern === '0000000' || pattern === '1111111') return '';
	if (pattern === '1111100') return t(' en semaine');
	if (pattern === '0000011') return t(' le week-end');
	const missing = DAYS.filter(([day]) => !days.includes(day));
	if (missing.length === 1) return t(' sauf le {value}', { value: missing[0][1] });
	const names = DAYS.filter(([day]) => days.includes(day)).map(([, name]) => name);
	return t(' le {listed}', { listed: listed(names, t('et')) });
}

/** « si la maison », mais « s’il fait nuit ». */
const iff = (text: string) =>
	text.startsWith('il ') ? t('s’{text}', { text }) : t('si {text}', { text });

/** « a, b et c ». */
function listed(parts: string[], last: string): string {
	if (parts.length < 2) return parts.join('');
	return `${parts.slice(0, -1).join(', ')} ${last} ${parts.at(-1)}`;
}

const held = (seconds?: number) =>
	seconds ? t(' pendant {duration}', { duration: duration(seconds) }) : '';

function testText(test: Test, tense: Tense): string {
	const words = testWords(test, tense);
	return isNumber(test) ? `${words} ${written(test.capability, test.value)}` : words;
}

function sunText(event: SunEvent, side: number, shift: string): string {
	if (event === 'sunrise') {
		if (side < 0) return t('le soleil se lève avec {shift} d’avance', { shift });
		return side > 0
			? t('le soleil se lève avec {shift} de retard', { shift })
			: t('le soleil se lève');
	}
	if (side < 0) return t('le soleil se couche avec {shift} d’avance', { shift });
	return side > 0
		? t('le soleil se couche avec {shift} de retard', { shift })
		: t('le soleil se couche');
}

export function triggerText(trigger: Trigger, { home }: Names): string {
	switch (trigger.on) {
		case 'state':
			return `${deviceName(home, trigger.device)} ${testText(trigger.test, 'happens')}${held(trigger.held_s)}`;
		case 'action':
			return `${deviceName(home, trigger.device)} ${triggerWords(trigger)}`;
		case 'availability':
			return `${deviceName(home, trigger.device)} ${triggerWords(trigger)}${held(trigger.held_s)}`;
		case 'time':
			return t('il est {at}{daysWords}', { at: trigger.at, daysWords: daysWords(trigger.days) });
		case 'sun': {
			const minutes = trigger.offset_min ?? 0;
			const shift = duration(Math.abs(minutes) * 60);
			return `${sunText(trigger.event, Math.sign(minutes), shift)}${daysWords(trigger.days)}`;
		}
		case 'presence':
			return `${trigger.home ? t('la première personne rentre') : t('la dernière personne part')}${held(trigger.held_s)}`;
	}
}

/** Un groupe dans un autre garde ses limites. */
function grouped(condition: Condition, names: Names): string {
	const text = conditionText(condition, names);
	const many = 'conditions' in condition && condition.conditions.length > 1;
	return many ? `(${text})` : text;
}

export function conditionText(condition: Condition, names: Names): string {
	switch (condition.if) {
		case 'state':
			return `${deviceName(names.home, condition.device)} ${testText(condition.test, 'holds')}`;
		case 'time':
			return t('il est entre {after} et {before}{daysWords}', {
				after: condition.after,
				before: condition.before,
				daysWords: daysWords(condition.days)
			});
		case 'sun':
			return condition.up ? t('il fait jour') : t('il fait nuit');
		case 'presence':
			return condition.home ? t('quelqu’un est à la maison') : t('la maison est vide');
		case 'all':
		case 'any': {
			const parts = condition.conditions.map((part) => grouped(part, names));
			if (parts.length === 0) return condition.if === 'all' ? t('toujours') : t('jamais');
			return parts.join(condition.if === 'all' ? t(' et ') : t(' ou '));
		}
		case 'not': {
			const text = grouped(condition.condition, names);
			return text.startsWith('il ')
				? t('il est faux qu’{text}', { text })
				: t('il est faux que {text}', { text });
		}
	}
}

export function orderText({ device, ...command }: Order, home: Home): string {
	const number = commandNumber(command);
	const reached = number
		? written(number.capability, number.value)
		: command.command === 'set_color' && colorName(command.value).toLowerCase();
	const value = reached ? t(' à {written}', { written: reached }) : '';
	return `${commandWords(command)} ${deviceName(home, device)}${value}`;
}

export function actionText(action: Action, names: Names): string {
	switch (action.do) {
		case 'command':
			return orderText(action, names.home);
		case 'scene': {
			const scene = names.scenes.find(({ id }) => id === action.scene);
			return scene
				? t('appliquer la scène « {name} »', { name: scene.name })
				: t('appliquer la scène absente');
		}
		case 'wait':
			return t('attendre {duration}', { duration: duration(action.seconds) });
		case 'if': {
			const then = actionsText(action.then, names) || t('ne rien faire');
			const otherwise = action.else?.length
				? t(', sinon {actionsText}', { actionsText: actionsText(action.else, names) })
				: '';
			return `(${iff(conditionText(action.condition, names))}, ${then}${otherwise})`;
		}
	}
}

const actionsText = (actions: Action[], names: Names) =>
	listed(
		actions.map((action) => actionText(action, names)),
		t('puis')
	);

/** L'automatisation entière, en une phrase. */
export function sentence({ triggers, conditions, actions }: Automation, names: Names): string {
	const when = triggers.map((trigger) => triggerText(trigger, names)).join(t(' ou quand '));
	const all: Condition = { if: 'all', conditions };
	const only = conditions.length > 0 ? `, ${iff(conditionText(all, names))}` : '';
	return t('Quand {when}{only}, {actionsText}.', {
		when,
		only,
		actionsText: actionsText(actions, names)
	});
}

/** Une phrase vide, à compléter. L'appareil vide reste à choisir. */
export function newAutomation(): Automation {
	return {
		name: '',
		enabled: true,
		mode: { type: 'single' },
		triggers: [newTrigger('device')],
		conditions: [],
		actions: [newAction('command')]
	};
}

export type TriggerKind = 'device' | 'time' | 'sun' | 'presence';

export const TRIGGER_KINDS: [TriggerKind, string][] = [
	['device', t('Un appareil change')],
	['time', t('Il est une certaine heure')],
	['sun', t('Le soleil se lève ou se couche')],
	['presence', t('Quelqu’un rentre ou tout le monde part')]
];

const UNSET: Test = { comparison: 'equal', capability: 'power', value: true };

export function newTrigger(kind: TriggerKind): Trigger {
	switch (kind) {
		case 'device':
			return { on: 'state', device: '', test: { ...UNSET } };
		case 'time':
			return { on: 'time', at: '07:00' };
		case 'sun':
			return { on: 'sun', event: 'sunset' };
		case 'presence':
			return { on: 'presence', home: false };
	}
}

export const CONDITION_KINDS: [Condition['if'], string][] = [
	['state', t('L’état d’un appareil')],
	['time', t('Une plage horaire')],
	['sun', t('Le jour ou la nuit')],
	['presence', t('Quelqu’un est là ou non')],
	['any', t('Au moins une parmi plusieurs')],
	['all', t('Plusieurs à la fois')],
	['not', t('Le contraire d’une condition')]
];

export function newCondition(kind: Condition['if']): Condition {
	switch (kind) {
		case 'state':
			return { if: kind, device: '', test: { ...UNSET } };
		case 'time':
			return { if: kind, after: '22:00', before: '07:00' };
		case 'sun':
			return { if: kind, up: false };
		case 'presence':
			return { if: kind, home: true };
		case 'any':
		case 'all':
			return { if: kind, conditions: [newCondition('state'), newCondition('state')] };
		case 'not':
			return { if: kind, condition: newCondition('state') };
	}
}

export const ACTION_KINDS: [Action['do'], string][] = [
	['command', t('Commander un appareil')],
	['scene', t('Appliquer une scène')],
	['wait', t('Attendre')],
	['if', t('Choisir selon une condition')]
];

export function newAction(kind: Action['do']): Action {
	switch (kind) {
		case 'command':
			return { do: kind, ...newOrder() };
		case 'scene':
			return { do: kind, scene: 0 };
		case 'wait':
			return { do: kind, seconds: 120 };
		case 'if':
			return { do: kind, condition: newCondition('state'), then: [newAction('command')] };
	}
}

export const newOrder = (): Order => ({ device: '', command: 'set_power', value: true });

export const MODE_NAMES: [Mode['type'], string][] = [
	['single', t('continuer sans recommencer')],
	['restart', t('recommencer du début')],
	['queued', t('recommencer une fois finie')],
	['parallel', t('se lancer une fois de plus en même temps')]
];

export function newMode(type: Mode['type']): Mode {
	return type === 'queued' || type === 'parallel' ? { type, max: 5 } : { type };
}

/** Un déclencheur ou une condition dépend du soleil : il faut le lieu de la maison. */
export function usesSun({ triggers, conditions, actions }: Automation): boolean {
	const inCondition = (condition: Condition): boolean =>
		condition.if === 'sun' ||
		('conditions' in condition && condition.conditions.some(inCondition)) ||
		('condition' in condition && inCondition(condition.condition));
	const inAction = (action: Action): boolean =>
		action.do === 'if' &&
		(inCondition(action.condition) || [...action.then, ...(action.else ?? [])].some(inAction));
	return (
		triggers.some(({ on }) => on === 'sun') ||
		conditions.some(inCondition) ||
		actions.some(inAction)
	);
}

/**
 * Les réglages actuels des appareils d'une pièce, pour en faire une scène.
 * Une serrure n'y entre pas : une ambiance ne doit pas ouvrir la porte.
 */
export function ordersOf(live: Pick<LiveHome, 'home' | 'states'>, room: string): Order[] {
	const devices = live.home.devices.filter(({ placement }) => placement?.room === room);
	return devices.flatMap(({ id: device, capabilities }): Order[] => {
		const number = (capability: NumberCapability) =>
			capabilities.includes(capability) ? numberOf(live, device, capability) : undefined;
		const orders: Order[] = [];
		const on = switchOf(live, device, 'power');
		const brightness = number('brightness');
		const white = number('color_temperature');
		const color = capabilities.includes('color') ? colorOf(live, device) : undefined;
		const cover = number('cover_position');
		const target = number('target_temperature');
		const volume = number('volume');
		if (on === false) return [{ device, command: 'set_power', value: false }];
		// Régler la luminosité allume aussi la lampe.
		if (on && brightness) orders.push({ device, command: 'set_brightness', value: brightness });
		else if (on) orders.push({ device, command: 'set_power', value: true });
		// Une lampe colorée garde en mémoire son dernier blanc.
		if (on && color && (color.saturation > 0 || !white)) {
			orders.push({ device, command: 'set_color', value: color });
		} else if (on && white) orders.push({ device, command: 'set_color_temperature', value: white });
		if (cover !== undefined) orders.push({ device, command: 'set_cover_position', value: cover });
		if (target !== undefined) {
			orders.push({ device, command: 'set_target_temperature', value: target });
		}
		if (volume !== undefined) orders.push({ device, command: 'set_volume', value: volume });
		return orders;
	});
}

/** Les couleurs à choisir pour cette commande, avec la sienne si elle n'a pas de nom. */
export function colorsFor(color: Color): { value: string; label: string; color: Color }[] {
	const named = COLORS.map(({ name, color }) => ({ value: colorKey(color), label: name, color }));
	const own = colorKey(color);
	if (named.some(({ value }) => value === own)) return named;
	const label = t('{name}, réglage actuel', { name: colorName(color) });
	return [{ value: own, label, color }, ...named];
}
