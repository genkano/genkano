import { en } from './en';

export type Language = 'fr' | 'en';

export const LANGUAGES: { value: Language; name: string }[] = [
	{ value: 'fr', name: 'Français' },
	{ value: 'en', name: 'English' }
];

/** Le choix de cet écran, sinon la première langue du navigateur que l'interface connaît. */
export function pick(chosen: string | null, preferred: readonly string[]): Language {
	const known = [chosen, ...preferred].map((tag) => tag?.toLowerCase().split('-')[0]);
	return LANGUAGES.find(({ value }) => value === known.find(isKnown))?.value ?? 'fr';
}

const isKnown = (tag?: string) => LANGUAGES.some(({ value }) => value === tag);

function detect(): Language {
	// Les tests lisent les phrases d'origine.
	if (typeof document === 'undefined') return 'fr';
	let chosen: string | null = null;
	try {
		chosen = localStorage.getItem('language');
	} catch {
		// Sans stockage, la langue du navigateur suffit.
	}
	return pick(chosen, navigator.languages);
}

/** La langue de cet écran. Un changement recharge la page : rien d'autre n'a à la suivre. */
export const language: Language = detect();

if (typeof document !== 'undefined') document.documentElement.lang = language;

/** Pour écrire les nombres et les dates. L'anglais suit la région du navigateur. */
export const LOCALE =
	language === 'en' ? (navigator.languages.find((tag) => /^en\b/i.test(tag)) ?? 'en') : 'fr';

export function chooseLanguage(next: Language) {
	try {
		localStorage.setItem('language', next);
	} catch {
		// Une navigation privée peut refuser : la langue du navigateur reste.
	}
	location.reload();
}

/** L'heure s'écrit 06:05 en français, et 6:05 en anglais. */
export const HOUR = language === 'fr' ? '2-digit' : 'numeric';

/** Le pluriel : « 0 pièce » en français, « 0 rooms » en anglais. */
export function several(count: number): boolean {
	return language === 'fr' ? count > 1 : count !== 1;
}

type Key = keyof typeof en;
type Names<K extends string> = K extends `${string}{${infer Name}}${infer Rest}`
	? Name | Names<Rest>
	: never;
type Values<K extends string> = [Names<K>] extends [never]
	? []
	: [Record<Names<K>, string | number>];

/**
 * Une phrase dans la langue de l'écran. Elle s'écrit en français dans le code, et
 * `en.ts` la traduit. Un mot aux deux sens porte un contexte : `t('à|at')`.
 */
export function t<K extends Key>(key: K, ...values: Values<K>): string {
	const text: string = language === 'en' ? en[key] : key.split('|')[0];
	const known = values[0] as Record<string, string | number> | undefined;
	return known ? text.replace(/\{(\w+)\}/g, (_, name) => String(known[name])) : text;
}
