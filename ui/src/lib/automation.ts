import { gesture, MODES } from './format';
import { numberOf, switchOf, type LiveHome } from './live';
import type {
	Action,
	Automation,
	Capability,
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
	SwitchCapability,
	Test,
	Trigger
} from './model';
import { QUANTITIES, written } from './quantity';

type Home = Snapshot['home'];

/** Ce que dit un agent IA avant d'appliquer une scène qui ouvre une serrure. */
export function unlocking({ name, commands }: Scene): string | undefined {
	return commands.some((order) => order.command === 'set_lock' && !order.value)
		? `Appliquer « ${name} », qui déverrouille une porte.`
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
	power: { true: ['s’allume', 'est en marche'], false: ['s’éteint', 'est à l’arrêt'] },
	lock: {
		true: ['se verrouille', 'a le verrou fermé'],
		false: ['se déverrouille', 'a le verrou ouvert']
	},
	lock_jammed: {
		true: ['se bloque', 'a le pêne bloqué'],
		false: ['se débloque', 'a le pêne libre']
	},
	heating: {
		true: ['se met à chauffer', 'chauffe'],
		false: ['cesse de chauffer', 'ne chauffe pas']
	},
	occupancy: {
		true: ['détecte quelqu’un', 'détecte quelqu’un'],
		false: ['ne détecte plus personne', 'ne détecte personne']
	},
	contact: {
		true: ['signale une ouverture', 'signale une ouverture'],
		false: ['signale une fermeture', 'signale une fermeture']
	},
	smoke: {
		true: ['détecte de la fumée', 'détecte de la fumée'],
		false: ['ne détecte plus de fumée', 'ne détecte pas de fumée']
	},
	carbon_monoxide: {
		true: ['détecte du monoxyde de carbone', 'détecte du monoxyde de carbone'],
		false: ['ne détecte plus de monoxyde de carbone', 'ne détecte pas de monoxyde de carbone']
	},
	water_leak: {
		true: ['détecte une fuite d’eau', 'détecte une fuite d’eau'],
		false: ['ne détecte plus de fuite d’eau', 'ne détecte pas de fuite d’eau']
	}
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
		return tense === 'happens' ? `passe en mode ${mode}` : `est en mode ${mode}`;
	}
	if (!isNumber(test)) {
		return SWITCHES[test.capability][test.value ? 'true' : 'false'][tense === 'happens' ? 0 : 1];
	}
	const { noun } = QUANTITIES[test.capability];
	const verb = tense === 'happens' ? 'atteint' : 'a';
	if (test.comparison === 'equal') return `${verb} ${noun} de`;
	// Plus de mireds, donc moins de kelvins.
	const more = (test.comparison === 'above') !== (test.capability === 'color_temperature');
	return `${verb} ${noun} de ${more ? 'plus' : 'moins'} de`;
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
		if (isSwitch(capability)) {
			return [true, false].map((value) => ({ comparison: 'equal', capability, value }));
		}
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
			return `reçoit « ${gesture(trigger.action)} »`;
		case 'availability':
			return trigger.available ? 'répond de nouveau' : 'ne répond plus';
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

const VERBS: Record<Command['command'], string> = {
	set_power: 'allumer',
	set_brightness: 'régler la luminosité de',
	set_color_temperature: 'régler le blanc de',
	set_cover_position: 'régler l’ouverture de',
	set_target_temperature: 'régler la consigne de',
	set_lock: 'verrouiller',
	set_heating_mode: 'mettre en mode'
};

function commandWords(command: Command): string {
	switch (command.command) {
		case 'set_power':
			return command.value ? 'allumer' : 'éteindre';
		case 'set_lock':
			return command.value ? 'verrouiller' : 'déverrouiller';
		case 'set_heating_mode':
			return `${VERBS.set_heating_mode} ${MODES[command.value].toLowerCase()}`;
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
	return typeof command.value === 'number'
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
			case 'heating_mode':
				return (device.thermostat?.modes ?? []).map((value) => ({
					command: 'set_heating_mode',
					value
				}));
			case 'brightness':
			case 'color_temperature':
			case 'cover_position':
			case 'target_temperature': {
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
	if (!device) return id ? 'un appareil absent' : 'un appareil';
	const room = roomName(home, device);
	return room ? `${device.name} (${room})` : device.name;
}

export function roomName(home: Home, { placement }: Device): string | undefined {
	const rooms = home.floors.flatMap((floor) => floor.rooms);
	return rooms.find((room) => room.id === placement?.room)?.name;
}

export const UNITS = [
	{ seconds: 3600, one: 'heure', many: 'heures' },
	{ seconds: 60, one: 'minute', many: 'minutes' },
	{ seconds: 1, one: 'seconde', many: 'secondes' }
];

/** La plus grande unité qui tombe juste. */
export function unitOf(seconds: number) {
	return UNITS.find((unit) => seconds % unit.seconds === 0) ?? UNITS[2];
}

function duration(seconds: number): string {
	const unit = unitOf(seconds);
	const count = seconds / unit.seconds;
	return `${count}\u00a0${count > 1 ? unit.many : unit.one}`;
}

export const DAYS: [Day, string][] = [
	['monday', 'lundi'],
	['tuesday', 'mardi'],
	['wednesday', 'mercredi'],
	['thursday', 'jeudi'],
	['friday', 'vendredi'],
	['saturday', 'samedi'],
	['sunday', 'dimanche']
];

/** « en semaine », ou rien si tous les jours comptent. */
export function daysWords(days: Day[] = []): string {
	const chosen = DAYS.map(([day]) => days.includes(day));
	const pattern = chosen.map(Number).join('');
	if (pattern === '0000000' || pattern === '1111111') return '';
	if (pattern === '1111100') return ' en semaine';
	if (pattern === '0000011') return ' le week-end';
	const missing = DAYS.filter(([day]) => !days.includes(day));
	if (missing.length === 1) return ` sauf le ${missing[0][1]}`;
	return ` le ${listed(
		DAYS.filter(([day]) => days.includes(day)).map(([, name]) => name),
		'et'
	)}`;
}

/** « si la maison », mais « s’il fait nuit ». */
const iff = (text: string) => (text.startsWith('il ') ? `s’${text}` : `si ${text}`);

/** « a, b et c ». */
function listed(parts: string[], last: string): string {
	if (parts.length < 2) return parts.join('');
	return `${parts.slice(0, -1).join(', ')} ${last} ${parts.at(-1)}`;
}

const held = (seconds?: number) => (seconds ? ` pendant ${duration(seconds)}` : '');

function testText(test: Test, tense: Tense): string {
	const words = testWords(test, tense);
	return isNumber(test) ? `${words} ${written(test.capability, test.value)}` : words;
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
			return `il est ${trigger.at}${daysWords(trigger.days)}`;
		case 'sun': {
			const minutes = trigger.offset_min ?? 0;
			const shift = duration(Math.abs(minutes) * 60);
			const early = minutes < 0 ? 'd’avance' : 'de retard';
			const event = trigger.event === 'sunrise' ? 'le soleil se lève' : 'le soleil se couche';
			return `${event}${minutes ? ` avec ${shift} ${early}` : ''}${daysWords(trigger.days)}`;
		}
		case 'presence':
			return `${trigger.home ? 'la première personne rentre' : 'la dernière personne part'}${held(trigger.held_s)}`;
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
			return `il est entre ${condition.after} et ${condition.before}${daysWords(condition.days)}`;
		case 'sun':
			return condition.up ? 'il fait jour' : 'il fait nuit';
		case 'presence':
			return condition.home ? 'quelqu’un est à la maison' : 'la maison est vide';
		case 'all':
		case 'any': {
			const parts = condition.conditions.map((part) => grouped(part, names));
			if (parts.length === 0) return condition.if === 'all' ? 'toujours' : 'jamais';
			return parts.join(condition.if === 'all' ? ' et ' : ' ou ');
		}
		case 'not': {
			const text = grouped(condition.condition, names);
			return `il est faux ${text.startsWith('il ') ? 'qu’' : 'que '}${text}`;
		}
	}
}

export function orderText({ device, ...command }: Order, home: Home): string {
	const number = commandNumber(command);
	const value = number ? ` à ${written(number.capability, number.value)}` : '';
	return `${commandWords(command)} ${deviceName(home, device)}${value}`;
}

export function actionText(action: Action, names: Names): string {
	switch (action.do) {
		case 'command':
			return orderText(action, names.home);
		case 'scene': {
			const scene = names.scenes.find(({ id }) => id === action.scene);
			return `appliquer la scène ${scene ? `« ${scene.name} »` : 'absente'}`;
		}
		case 'wait':
			return `attendre ${duration(action.seconds)}`;
		case 'if': {
			const then = actionsText(action.then, names) || 'ne rien faire';
			const otherwise = action.else?.length ? `, sinon ${actionsText(action.else, names)}` : '';
			return `(${iff(conditionText(action.condition, names))}, ${then}${otherwise})`;
		}
	}
}

const actionsText = (actions: Action[], names: Names) =>
	listed(
		actions.map((action) => actionText(action, names)),
		'puis'
	);

/** L'automatisation entière, en une phrase. */
export function sentence({ triggers, conditions, actions }: Automation, names: Names): string {
	const when = triggers.map((trigger) => triggerText(trigger, names)).join(' ou quand ');
	const all: Condition = { if: 'all', conditions };
	const only = conditions.length > 0 ? `, ${iff(conditionText(all, names))}` : '';
	return `Quand ${when}${only}, ${actionsText(actions, names)}.`;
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
	['device', 'Un appareil change'],
	['time', 'Il est une certaine heure'],
	['sun', 'Le soleil se lève ou se couche'],
	['presence', 'Quelqu’un rentre ou tout le monde part']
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
	['state', 'L’état d’un appareil'],
	['time', 'Une plage horaire'],
	['sun', 'Le jour ou la nuit'],
	['presence', 'Quelqu’un est là ou non'],
	['any', 'Au moins une parmi plusieurs'],
	['all', 'Plusieurs à la fois'],
	['not', 'Le contraire d’une condition']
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
	['command', 'Commander un appareil'],
	['scene', 'Appliquer une scène'],
	['wait', 'Attendre'],
	['if', 'Choisir selon une condition']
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
	['single', 'continuer sans recommencer'],
	['restart', 'recommencer du début'],
	['queued', 'recommencer une fois finie'],
	['parallel', 'se lancer une fois de plus en même temps']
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
		const cover = number('cover_position');
		const target = number('target_temperature');
		if (on === false) return [{ device, command: 'set_power', value: false }];
		// Régler la luminosité allume aussi la lampe.
		if (on && brightness) orders.push({ device, command: 'set_brightness', value: brightness });
		else if (on) orders.push({ device, command: 'set_power', value: true });
		if (on && white) orders.push({ device, command: 'set_color_temperature', value: white });
		if (cover !== undefined) orders.push({ device, command: 'set_cover_position', value: cover });
		if (target !== undefined) {
			orders.push({ device, command: 'set_target_temperature', value: target });
		}
		return orders;
	});
}
