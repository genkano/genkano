/** Types JSON de `crates/model`. Les distances sont en centimètres. */

/** Arrêté, selon le programme de l'appareil, ou selon la consigne. */
export type HeatingMode = 'off' | 'auto' | 'heat';

/** Sur sa base, au travail, à l'arrêt ailleurs, sur le retour, ou en attente d'aide. */
export type Vacuum = 'docked' | 'cleaning' | 'paused' | 'returning' | 'stuck';

/** La couleur d'une lampe, sans sa luminosité. Blanche si l'intensité est nulle. */
export interface Color {
	/** De 0 à 359 degrés : rouge à 0, vert à 120, bleu à 240. */
	hue: number;
	/** De 0 à 100. */
	saturation: number;
}

export type State =
	| {
			capability:
				| 'power'
				| 'lock'
				| 'heating'
				| 'lock_jammed'
				| 'occupancy'
				| 'contact'
				| 'smoke'
				| 'carbon_monoxide'
				| 'water_leak'
				| 'playing';
			value: boolean;
	  }
	| { capability: 'heating_mode'; value: HeatingMode }
	| { capability: 'vacuum'; value: Vacuum }
	| { capability: 'color'; value: Color }
	| {
			capability:
				| 'brightness'
				| 'color_temperature'
				| 'cover_position'
				| 'target_temperature'
				| 'temperature'
				| 'humidity'
				| 'illuminance'
				| 'consumption'
				| 'battery'
				| 'volume';
			value: number;
	  };

export type Capability = State['capability'];
export type SwitchCapability = Extract<State, { value: boolean }>['capability'];
export type NumberCapability = Extract<State, { value: number }>['capability'];

export interface Position {
	x: number;
	y: number;
}

export interface Rect extends Position {
	width: number;
	length: number;
}

export interface Room {
	id: string;
	name: string;
	/** Avec un contour, le rectangle qui l'entoure au plus juste. */
	area: Rect;
	/** Les coins d'une pièce qui n'est pas un rectangle, dans l'ordre des murs. */
	outline?: Position[];
}

export interface Floor {
	id: string;
	name: string;
	width: number;
	length: number;
	rooms: Room[];
}

export interface Placement {
	room: string;
	position: Position;
}

/** Les limites d'un chauffage, en dixièmes de degré. */
export interface Thermostat {
	min: number;
	max: number;
	step: number;
	/** Vide si le mode ne se choisit pas. */
	modes: HeatingMode[];
}

export interface Device {
	id: string;
	name: string;
	placement: Placement | null;
	capabilities: Capability[];
	thermostat?: Thermostat;
	/** Ce que ses boutons peuvent annoncer, par exemple `single`. */
	actions?: string[];
	/** Se regarde en direct. Ajouté par `live.ts`, d'après la liste des caméras. */
	camera?: boolean;
	/** Les réglages que son extension décrit. Ajoutés par `live.ts`. */
	controls?: Control[];
	/** Le plan que son extension dessine. Ajouté par `live.ts`. */
	map?: DrawnMap;
	/** Un administrateur ne veut pas le voir. Ajouté par `live.ts`. */
	hidden?: boolean;
	/** Les informations à ne pas montrer, d'après `details.ts`. Ajoutées par `live.ts`. */
	concealed?: string[];
}

/** La valeur d'un réglage décrit par une extension, écrite aussi dans `crates/link/src/controls.rs`. */
export type Reading = boolean | number | string;

/** Un réglage décrit par une extension. Genkano le montre sans savoir ce qu'il fait. */
export type Control = {
	id: string;
	name: string;
	/** L'onglet où le montrer. Sans lui, il reste avec les commandes de l'appareil. */
	group?: string;
	/** Ce qui va se passer, à accepter avant. */
	confirm?: string;
	value: Reading | null;
} & (
	| { kind: 'switch' | 'button' | 'text' }
	/** Un texte à écrire, d'au plus `longest` caractères. */
	| { kind: 'entry'; longest: number }
	/** Un élément d'une liste, décrit par sa valeur, et ce qu'on peut en faire. */
	| { kind: 'actions'; options: { value: string; label: string; confirm?: string }[] }
	| { kind: 'choice'; options: { value: string; label: string }[] }
	| {
			kind: 'number';
			/** Sans virgule, comme la valeur : 215 vaut 21,5 avec une décimale. */
			min: number;
			max: number;
			step: number;
			decimals: number;
			unit: string | null;
	  }
);

/** Un endroit d'un plan, depuis le haut à gauche : `[x, y]`. */
export type MapPoint = [number, number];

/** Une partie d'un plan, comme une pièce. */
export interface MapZone {
	name: string;
	/** Des contours fermés. Ce qui est entouré deux fois est un trou. */
	outline: MapPoint[][];
	/** L'interrupteur de l'appareil qui la choisit. */
	control?: string;
}

/** Un repère, qui peut bouger. */
export interface MapMark {
	sign: 'device' | 'base';
	at: MapPoint;
	/** En degrés depuis le haut, dans le sens des aiguilles d'une montre. */
	heading?: number;
}

/** Le plan qu'une extension dessine pour un appareil, écrit aussi dans `crates/link/src/maps.rs`. */
export interface DrawnMap {
	width: number;
	height: number;
	zones: MapZone[];
	marks: MapMark[];
}

export interface Snapshot {
	home: { floors: Floor[]; devices: Device[] };
	states: Record<string, State[]>;
}

export type Command =
	| { command: 'set_power' | 'set_lock' | 'set_playing'; value: boolean }
	| { command: 'set_heating_mode'; value: HeatingMode }
	| { command: 'set_vacuum'; value: 'clean' | 'pause' | 'dock' }
	| { command: 'set_color'; value: Color }
	| {
			command:
				| 'set_brightness'
				| 'set_color_temperature'
				| 'set_cover_position'
				| 'set_target_temperature'
				| 'set_volume';
			value: number;
	  };

export type CommandStatus =
	{ status: 'requested' | 'sent' | 'confirmed' } | { status: 'failed'; reason: string };

export type HomeEvent = { at_ms: number; device: string } & (
	| { event: 'state_changed'; data: State }
	| { event: 'action_triggered'; data: string }
	| { event: 'availability_changed'; data: boolean }
	| { event: 'command_updated'; data: { id: number; status: CommandStatus } }
);

/** Le plan envoyé à `/api/v1/plan`. */
export interface Plan {
	floors: Floor[];
	/** La place des appareils, par identifiant. */
	placements: Record<string, Placement>;
}

/** Ce qui relie des appareils : Zigbee2MQTT, le serveur Matter, ou les appareils ESPHome eux-mêmes. */
export type Source = 'zigbee' | 'matter' | 'esphome';

/** L'avancement de la reconnaissance d'un appareil. `needs_code` : il affiche un code à recopier, ou demande un accord. */
export type Progress = 'joining' | 'needs_code' | 'ready' | 'failed' | 'unsupported';

/** La santé d'un appareil physique. */
export interface Health {
	silent: boolean;
	/** Le dernier message d'un appareil muet, ou `null` s'il n'a rien dit depuis le démarrage. */
	last_heard_ms: number | null;
	battery: number | null;
	weak_battery: boolean;
	weak_link: boolean;
}

/** Ce qu'un écran ESPHome demande, et l'appareil de la maison qui répond. */
export interface Call {
	/** Le nom écrit dans l'écran, par exemple `light.salon`. */
	name: string;
	device: string | null;
}

/** Un appareil physique du réseau Zigbee ou Matter, ou un appareil ESPHome. */
export interface Node {
	address: string;
	name: string;
	/** La marque et le modèle, s'ils sont reconnus. */
	product: string | null;
	progress: Progress;
	/** Ce que Genkano en tire : deux appareils pour un interrupteur à deux touches. */
	devices: string[];
	health: Health;
	/** Absent si l'appareil ne commande rien. */
	calls?: Call[];
}

/** Le réseau Zigbee. */
export interface Network {
	/** Secondes avant la fermeture du réseau, ou `null` s'il est fermé. */
	open_s: number | null;
	/** Zigbee2MQTT contrôle lui-même la présence des appareils. */
	availability: boolean;
	nodes: Node[];
}

/** Le réseau Matter. */
export interface MatterNetwork {
	/** Le serveur Matter ajoute par Bluetooth un appareil tout neuf. */
	bluetooth: boolean;
	nodes: Node[];
}

/** Les appareils ESPHome. */
export interface EsphomeNetwork {
	nodes: Node[];
}

/** Une extension qui relie des appareils du réseau de la maison, ajoutés un par un. */
export interface LinkedNetwork {
	extension: string;
	name: string;
	/** Ces appareils demandent un accord sur leur écran, au lieu d'un code. */
	consent: boolean;
	/** Ces appareils se joignent par Bluetooth : leur adresse n'est pas celle d'un réseau. */
	bluetooth?: boolean;
	nodes: Node[];
}

/** Un appareil trouvé pour une extension, écrit aussi dans `crates/server/src/peers.rs`. */
export interface FoundPeer {
	name: string;
	model: string | null;
	host: string;
	/** Il est déjà relié à cette adresse. */
	added: boolean;
}

/** Un appareil ESPHome qui se présente sur le réseau, écrit aussi dans `crates/server/src/esphome.rs`. */
export interface FoundBoard {
	/** Absente si l'appareil ne la dit pas. */
	address: string | null;
	name: string;
	host: string;
	port: number;
	encrypted: boolean;
}

/** Un appui sur un bouton. */
export interface LastAction {
	at_ms: number;
	action: string;
}

/** Messages de `/api/v1/devices/{id}/live`, écrits par `crates/server/src/cameras.rs`. */
export type CameraMessage =
	| { type: 'ready'; ice_servers: RTCIceServer[] }
	| { type: 'answer'; sdp: string }
	| { type: 'candidate'; candidate: RTCIceCandidateInit }
	| { type: 'failed'; reason: string };

/** Messages de `/api/v1/live`, écrits par `crates/server`. */
export type ServerMessage =
	| ({
			type: 'snapshot';
			simulated: boolean;
			/** Les programmes injoignables, parmi ceux que la maison utilise. */
			offline: Source[];
			revision: number;
			unavailable: string[];
			/** Les appareils que les écrans ne montrent pas. */
			hidden: string[];
			/** Les informations qu'ils ne montrent pas, par appareil. */
			concealed: Record<string, string[]>;
			/** Les appareils à voir en direct. */
			cameras: string[];
			/** Les réglages décrits par les extensions, par appareil. */
			controls: Record<string, Control[]>;
			/** Les plans dessinés par les extensions, par appareil. */
			maps: Record<string, DrawnMap>;
			/** Le dernier appui sur les boutons de chaque appareil. */
			actions: Record<string, LastAction>;
			/** Absent si la maison n'utilise pas Zigbee. */
			network: Network | null;
			/** Absent si la maison n'utilise pas Matter. */
			matter: MatterNetwork | null;
			/** Absent dans la maison simulée, ou si l'extension est arrêtée. */
			esphome: EsphomeNetwork | null;
			linked: LinkedNetwork[];
			theme: Theme;
			cards: ExtensionCard[];
			screens: ExtensionScreen[];
			automated: boolean;
			/** Change avec les textes des extensions, à lire dans `phrases/{langue}`. */
			phrases: number;
	  } & Snapshot)
	| { type: 'theme'; theme: Theme }
	/** Tous les appareils que les écrans ne montrent pas. */
	| { type: 'hidden'; hidden: string[] }
	/** Toutes les informations qu'ils ne montrent pas. */
	| { type: 'concealed'; concealed: Record<string, string[]> }
	/** Toutes les caméras de la maison. */
	| { type: 'cameras'; cameras: string[] }
	/** Tous les réglages décrits par les extensions. */
	| { type: 'controls'; controls: Record<string, Control[]> }
	/** Tous les plans dessinés par les extensions. */
	| { type: 'maps'; maps: Record<string, DrawnMap> }
	| { type: 'marks'; device: string; marks: MapMark[] }
	| { type: 'reading'; device: string; control: string; value: Reading | null }
	/** Toutes les cartes des extensions. */
	| { type: 'cards'; cards: ExtensionCard[] }
	/** Tous les écrans des extensions en marche. */
	| { type: 'screens'; screens: ExtensionScreen[] }
	| { type: 'automated'; automated: boolean }
	| { type: 'phrases'; phrases: number }
	| { type: 'network'; network: Network }
	| { type: 'matter'; matter: MatterNetwork }
	| { type: 'esphome'; esphome: EsphomeNetwork }
	/** Toutes les extensions en marche qui relient des appareils du réseau. */
	| { type: 'linked'; linked: LinkedNetwork[] }
	| { type: 'offline'; offline: Source[] }
	| { type: 'event'; event: HomeEvent }
	| { type: 'rejected'; reason: string }
	/** Envoyé toutes les dix secondes : son absence trahit une connexion coupée. */
	| { type: 'alive' };

/** L'apparence de la maison, la même sur tous les écrans. */
export interface Theme {
	/** La teinte des fonds, des murs et des textes, de 0 à 359 degrés. */
	hue: number;
	/** L'intensité de cette teinte, de 0 à 100. */
	vividness: number;
	/** La teinte des pièces allumées, de 40 à 140 degrés. */
	light: number;
	corners: Corners;
}

export type Corners = 'square' | 'soft' | 'round';

/** Un administrateur dessine le plan et gère les comptes. Un membre pilote la maison. */
export type Role = 'admin' | 'member';

export interface Account {
	id: number;
	name: string;
	role: Role;
	/** Un code en plus du mot de passe, hors de la maison. */
	second_factor: boolean;
}

/** Réponse de `/api/v1/session`, écrite aussi dans `crates/server/src/api.rs`. */
export type Session =
	{ status: 'open' | 'setup' | 'signed_out' } | { status: 'signed_in'; account: Account };

/** Un téléphone à relier. Réponse de `/api/v1/second-factor`, écrite aussi dans `crates/server/src/api.rs`. */
export interface Pairing extends Squares {
	/** À recopier si le code QR ne se lit pas. */
	secret: string;
}

/** Le dessin d'un code QR. */
export interface Squares {
	/** Son côté, en cases. */
	size: number;
	/** Le tracé SVG des cases noires. */
	path: string;
}

/** Réponse de `/api/v1/remote`, écrite aussi dans `crates/server/src/tunnel.rs`. */
export type Remote = { hostname: string | null } & (
	| { status: 'stopped' | 'preparing' | 'connecting' | 'online' }
	/** Le serveur continue d'essayer. */
	| { status: 'failing'; problem: string }
);

/** Les mesures gardées dans l'historique, choisies dans `crates/server/src/history.rs`. */
export type MeasureCapability = 'temperature' | 'humidity' | 'consumption';

export type Period = 'day' | 'week' | 'month';

/** Réponse de `/api/v1/history`. Une durée sans mesure n'a pas de point. */
export interface Curve {
	start_s: number;
	end_s: number;
	step_s: number;
	/** Début du point, puis valeurs la plus basse, moyenne et la plus haute. */
	points: [at_s: number, low: number, mean: number, high: number][];
}

/** Une copie de la maison. */
export interface Backup {
	id: string;
	kind: 'nightly' | 'manual' | 'before' | 'imported' | 'update';
	at_ms: number;
	/** En octets. */
	size: number;
}

/** Réponse de `/api/v1/backups`, de la plus récente à la plus ancienne. */
export interface Backups {
	backups: Backup[];
	/** Pourquoi la dernière copie de la nuit a échoué. */
	problem: string | null;
}

/** Une extension du magasin, comparée à ce qui est installé. */
export interface Offer {
	id: string;
	name: string;
	version: string;
	description: string;
	translations?: Translations;
	permissions: Permissions;
	/** Ce que le magasin a vérifié, ou `null` pour un autre magasin. */
	badge: 'official' | 'verified' | 'checked' | 'unknown' | null;
	/** En octets. */
	size: number;
	shipped: boolean;
	/** La version en place, ou `null`. */
	installed: string | null;
	newer: boolean;
}

/** La dernière version publiée. Réponse de `/api/v1/updates/published`. */
export interface Published {
	version: string;
	newer: boolean;
	/** Ce qui a changé, sur GitHub. */
	page: string;
}

/** Réponse de `/api/v1/updates`, écrite aussi dans `crates/server/src/updates.rs`. */
export interface Installed {
	version: string;
	/** L'interface peut demander elle-même une mise à jour. */
	automatic: boolean;
	/** `restores` : revenir à cette version rend aussi la maison d'avant. */
	previous: { version: string; restores: boolean } | null;
	last: {
		wanted: 'update' | 'rollback';
		state: 'running' | 'done' | 'failed';
		step: UpdateStep | null;
	} | null;
	/** Rien avant la première recherche. */
	published: Published | null;
}

export type UpdateStep = 'download' | 'prepare' | 'backup' | 'restart';

/** Un message de `/api/v1/logs` et de `/api/v1/updates/log`, écrit aussi dans `crates/server/src/logs.rs`. */
export interface LogLine {
	at_ms: number;
	level: 'debug' | 'info' | 'warning' | 'error';
	/** L'extension qui a écrit ce message. */
	extension: string | null;
	text: string;
}

/** Compare une valeur à une autre, de la même capacité. */
export type Test = { comparison: 'equal' | 'above' | 'below' } & State;

export type Day =
	'monday' | 'tuesday' | 'wednesday' | 'thursday' | 'friday' | 'saturday' | 'sunday';

export type SunEvent = 'sunrise' | 'sunset';

/** Ce qui lance une automatisation. Écrit aussi dans `crates/automation/src/definition.rs`. */
export type Trigger =
	| { on: 'state'; device: string; test: Test; held_s?: number }
	| { on: 'action'; device: string; action: string }
	| { on: 'availability'; device: string; available: boolean; held_s?: number }
	/** Tous les jours si la liste manque. L'heure s'écrit « 07:30 ». */
	| { on: 'time'; at: string; days?: Day[] }
	/** Un décalage négatif lance avant. */
	| { on: 'sun'; event: SunEvent; offset_min?: number; days?: Day[] }
	| { on: 'presence'; home: boolean; held_s?: number };

export type Condition =
	| { if: 'state'; device: string; test: Test }
	| { if: 'time'; after: string; before: string; days?: Day[] }
	| { if: 'sun'; up: boolean }
	| { if: 'presence'; home: boolean }
	| { if: 'all' | 'any'; conditions: Condition[] }
	| { if: 'not'; condition: Condition };

/** Une commande et l'appareil visé. */
export type Order = { device: string } & Command;

export type Action =
	| ({ do: 'command' } & Order)
	| { do: 'scene'; scene: number }
	| { do: 'wait'; seconds: number }
	| { do: 'if'; condition: Condition; then: Action[]; else?: Action[] };

/** Que faire d'un déclenchement pendant une exécution. */
export type Mode = { type: 'single' | 'restart' } | { type: 'queued' | 'parallel'; max: number };

export interface Automation {
	name: string;
	enabled: boolean;
	mode: Mode;
	triggers: Trigger[];
	conditions: Condition[];
	actions: Action[];
}

export interface Scene {
	name: string;
	commands: Order[];
}

/** Un élément enregistré, avec son numéro. */
export type Numbered<T> = { id: number } & T;

/** Une carte d'un tableau de bord. Ce qu'elle montre peut avoir disparu depuis. */
export type Card =
	/** `full` montre tous les réglages, sinon seulement l'état et l'interrupteur. */
	| { card: 'device'; device: string; full: boolean }
	| { card: 'room'; room: string }
	| { card: 'scene'; scene: number }
	| { card: 'curve'; device: string; capability: MeasureCapability; period: Period }
	| { card: 'floor'; floor: string }
	/** Dessinée d’après une extension. */
	| { card: 'extension'; extension: string; id: string };

export interface Board {
	name: string;
	/** Toute la maison le voit, et un administrateur le modifie. */
	shared: boolean;
	cards: Card[];
}

/** L'endroit de la maison. */
export interface Place {
	latitude: number;
	longitude: number;
	time_zone: string;
}

/** Réponse de `/api/v1/presence`. `occupied` est `null` si personne ne l'a dit. */
export interface Presence {
	home: boolean;
	occupied: boolean | null;
}

/** Le résultat d'une condition : `null` si une valeur manquait. */
export interface Verdict {
	held: boolean | null;
	value?: State;
}

/** Réponse de `/api/v1/automations/{id}/traces`, écrite aussi dans `crates/automation/src/trace.rs`. */
export interface Trace {
	id: number;
	at_ms: number;
	/** Le numéro du déclencheur, ou `null` pour une reprise après un redémarrage. */
	trigger: number | null;
	/** Chaque condition, un groupe avant son contenu. */
	conditions: Verdict[];
	outcome: 'blocked' | 'busy' | 'too_often' | 'queued' | 'running' | 'finished' | 'interrupted';
	steps: Done[];
}

/** Une action faite. Les actions se comptent dans l'ordre, un « si » avant son contenu. */
export interface Done {
	action: number;
	at_ms: number;
	until_ms?: number;
	conditions?: Verdict[];
	problems?: { device: string | null; reason: string }[];
}

/** Une carte montrée par une extension. Ses textes viennent d'elle, jamais son dessin. */
export interface ExtensionCard {
	extension: string;
	/** Le nom de l'extension, toujours écrit sur la carte. */
	name: string;
	/** Unique dans l'extension. */
	id: string;
	title: string;
	lines: { label: string; value: string; important: boolean }[];
	buttons: { id: string; label: string }[];
}

/** Un écran d'une extension en marche, dans la navigation. */
export interface ExtensionScreen {
	extension: string;
	/** Le nom de l'extension, écrit sur l'écran si elle n'est pas livrée. */
	name: string;
	shipped: boolean;
	/** Unique dans l'extension. */
	id: string;
	title: string;
	icon: 'extension' | 'energy' | 'history';
	/** L'écran ne se montre que si un appareil donne cette valeur. */
	needs: Capability | null;
}

/** L'unité d'une valeur : dixièmes de degré, pour cent, watts ou joules. */
export type Unit = 'temperature' | 'humidity' | 'power' | 'energy';

/** Les réglages d'un écran, gardés dans son adresse. */
export type Settings = Record<string, string>;

export interface ScreenChoice {
	label: string;
	setting: string;
	value: string | null;
	options: { value: string; label: string; group: string | null }[];
	/** D'autres réglages qui changent avec celui-ci. */
	also: Settings;
}

export type ScreenControl =
	| ({ control: 'segments' } & ScreenChoice)
	| ({ control: 'menu' } & ScreenChoice)
	| {
			control: 'steps';
			title: string;
			previous_label: string;
			previous: Settings | null;
			next_label: string;
			next: Settings | null;
	  }
	| { control: 'remove'; label: string; settings: Settings };

export interface Bar {
	name: string;
	mark: string | null;
	value: number;
}

export interface Share {
	name: string;
	detail: string | null;
	value: number;
}

export type ScreenContent =
	| { content: 'text'; text: string }
	| { content: 'figure'; value: string; detail: string }
	| { content: 'bars'; label: string; unit: Unit; bars: Bar[] }
	/** De la plus grande part à la plus petite. */
	| { content: 'ranking'; unit: Unit; shares: Share[] }
	| ({ content: 'curve'; label: string; unit: Unit } & Curve);

export interface ScreenSection {
	title: string | null;
	label: string;
	controls: ScreenControl[];
	contents: ScreenContent[];
}

/**
 * Réponse de `/api/v1/extensions/{id}/screens/{screen}`, écrite aussi dans
 * `crates/extension/src/screens.rs`.
 */
export interface ScreenPage {
	text: string | null;
	/** Un total de la maison, suivi en direct par l'interface. */
	now: { label: string; capability: 'consumption' } | null;
	controls: ScreenControl[];
	arrangement: 'aside' | 'grid';
	sections: ScreenSection[];
	note: string | null;
	/** Ce que l'extension a choisi, à lui rendre à la prochaine demande. */
	settings: Settings;
}

/** Le compte en ligne qu'une extension demande. */
export type OnlineAccount = {
	service: string;
	/** Les seules adresses qui reçoivent l'accès au compte. */
	api?: string[];
	/** Un serveur et ses sous-domaines, avec qui garder une connexion ouverte. */
	stream?: string;
} & (
	| {
			/** La page où se connecter, puis celle où la personne arrive. */
			authorize: string;
			redirect: string;
			form?: undefined;
			own?: undefined;
	  }
	| { form: AccountForm; own?: undefined }
	/** L'extension relie elle-même le compte. */
	| { own: OwnSignIn; form?: undefined }
);

/** Ce qu'une extension montre pour relier elle-même un compte. */
export interface OwnSignIn {
	fields: {
		id: string;
		label: string;
		/** Où le trouver. */
		hint?: string;
		/** Il ne se montre pas pendant qu'il s'écrit. */
		secret: boolean;
	}[];
	/** La page du service qui aide à les remplir. */
	help?: string;
	/** Quoi faire du code QR. */
	scan?: string;
}

/** Ce qu'il faut faire ensuite pour relier un compte. Rien : il est relié. */
export type SignInStep = { way: 'page'; url: string } | ({ way: 'scan' } & Squares) | undefined;

/** Ce que la personne écrit pour relier un compte sans page de connexion. */
export interface AccountForm {
	fields: {
		id: string;
		label: string;
		/** Il ne se montre pas pendant qu'il s'écrit. */
		secret: boolean;
	}[];
	/** La page du service où trouver une clé. */
	help?: string;
	/** Où part ce que la personne écrit. */
	login: { url: string };
}

/** `expired` : le service n'accepte plus ce compte. */
export type AccountState = 'missing' | 'linked' | 'expired';

/** Ce qu'une extension demande, ou ce qui lui est accordé. */
export interface Permissions {
	read: Capability[];
	control: Capability[];
	/** Des serveurs, par exemple `https://api.example.com`. */
	network: string[];
	/** L’endroit approximatif de la maison. */
	place: boolean;
	/** Lire le passé des mesures qu’elle peut voir. */
	history: boolean;
	/** Exécuter les automatisations, donc voir et commander toute la maison. */
	automation: boolean;
	/** Des sujets du courtier MQTT, par exemple `zigbee2mqtt/#`. */
	mqtt: string[];
	/** Parler au serveur Matter de la maison, donc à tous ses appareils. */
	matter: boolean;
	/** Relier les appareils ESPHome et répondre à leurs écrans. */
	esphome: boolean;
	/** Relier un genre d'appareils du réseau, par exemple `_googlecast._tcp`. */
	local: {
		service: string;
		ports: number[];
		identity: boolean;
		/** Le fabricant, quand d'autres appareils s'annoncent pareil. */
		maker?: string;
		/** Des ports joints sans chiffrement. */
		clear?: number[];
		/** Réveiller un appareil en veille. */
		wake?: boolean;
		/** L'appareil demande un accord sur son écran, au lieu d'un code. */
		consent?: boolean;
		/** Le début du modèle, quand d'autres appareils s'annoncent pareil. */
		model?: string;
		/** Le port que l'appareil annonce, où l'extension chiffre elle-même. */
		announced?: boolean;
	} | null;
	/** Relier des appareils Bluetooth par les relais ESPHome, selon leurs fabricants. */
	bluetooth?: { makers: number[] } | null;
	/** Agir avec un compte en ligne, dont Genkano garde l'accès. */
	account?: OnlineAccount;
	/** Ouvrir la maison à Internet, derrière un second facteur. */
	tunnel: boolean;
	/** Les serveurs où ses caméras rencontrent un navigateur. Absent sans caméra. */
	live?: string[];
	/** Apporter ses propres appareils à la maison. */
	provide: boolean;
}

/** Les appareils confiés à une extension : tous, ou seulement ceux-ci. */
export type Entrusted = 'all' | { only: string[] };

/** Les textes d'une extension dans d'autres langues que la sienne, par langue. */
export type Translations = Record<string, Record<string, string> | undefined>;

/** Une extension de `/api/v1/extensions`, écrite aussi dans `crates/server/src/extensions.rs`. */
export type Extension = {
	id: string;
	name: string;
	version: string;
	description: string;
	translations?: Translations;
	/** L’empreinte de son auteur, ou `null` si elle n’est pas signée. */
	author: string | null;
	permissions: Permissions;
	/** Le dernier accord donné, peut-être à une version plus ancienne. */
	granted: { permissions: Permissions; devices: Entrusted } | null;
	enabled: boolean;
	/** Livrée avec Genkano : elle ne se retire pas. */
	shipped: boolean;
	/** Livrée, mais remplacée par une version plus récente du magasin. */
	replaced: boolean;
	/** Le magasin a retiré cette version : elle ne démarre plus. */
	withdrawn: boolean;
	/** Où en est le compte qu'elle demande, ou `null` si elle s'en passe. */
	account: AccountState | null;
} &
	/** `outdated` : elle est faite pour une autre version de Genkano, et ne démarre pas. */
	(
		| { status: 'to_accept' | 'stopped' | 'outdated' | 'starting' | 'running' }
		| { status: 'fallen'; reason: string; retry_s: number }
	);
