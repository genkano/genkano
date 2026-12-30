import { language } from './i18n';
import type { LiveHome } from './live';
import type { ExtensionScreen, ScreenPage, Settings } from './model';

/** Les réglages d'une adresse, en lecture seule. */
type Query = Omit<URLSearchParams, 'set' | 'append' | 'delete' | 'sort'>;

/** La page qui dessine les écrans des extensions. */
export const SCREEN = '/ecran/';

/** Ce qui désigne un écran dans une adresse, à part de ses réglages. */
export interface WantedScreen {
	extension: string;
	id: string;
}

/** Les écrans utiles dans cette maison. */
export function screensOf({ screens, home }: LiveHome): ExtensionScreen[] {
	return screens.filter(
		({ needs }) => !needs || home.devices.some(({ capabilities }) => capabilities.includes(needs))
	);
}

/** Un réglage vide revient au départ : il n'est pas écrit. */
function filled(settings: Settings): [string, string][] {
	return Object.entries(settings).filter(([, value]) => value !== '');
}

export function addressOf({ extension, id }: WantedScreen, settings: Settings = {}): string {
	return `${SCREEN}?${new URLSearchParams([
		['extension', extension],
		['screen', id],
		...filled(settings).map(([name, value]) => [`_${name}`, value])
	])}`;
}

export function wantedScreen(query: Query): WantedScreen {
	return { extension: query.get('extension') ?? '', id: query.get('screen') ?? '' };
}

/** Les réglages portent un trait bas : aucun ne se confond avec l'écran demandé. */
export function settingsOf(query: Query): Settings {
	return Object.fromEntries(
		[...query].flatMap(([name, value]) => (name.startsWith('_') ? [[name.slice(1), value]] : []))
	);
}

/** L'adresse où le serveur prépare l'écran, à l'heure de la personne. */
export function requestOf({ extension, id }: WantedScreen, settings: Settings): string {
	const zone = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
	const query = new URLSearchParams([
		['zone', zone],
		// Sans ce réglage, une extension écrit en français.
		...(language === 'fr' ? [] : [['language', language]]),
		...filled(settings)
	]);
	const [from, screen] = [extension, id].map(encodeURIComponent);
	return `extensions/${from}/screens/${screen}?${query}`;
}

/** Les réglages après un geste. Ceux que l'extension a choisis sont gardés. */
export function changed(before: Settings, page: ScreenPage, change: Settings): Settings {
	return Object.fromEntries(filled({ ...before, ...page.settings, ...change }));
}
