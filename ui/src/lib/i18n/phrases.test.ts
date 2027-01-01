import { existsSync, readFileSync } from 'node:fs';
import { afterEach, describe, expect, it } from 'vitest';
import { brought } from './brought.svelte';
import { english, introduced, said } from './phrases';
import { table, translate } from './table';

const read = (path: string) =>
	readFileSync(new URL(`../../../../${path}`, import.meta.url), 'utf8').split(
		'#[cfg(test)]\nmod '
	)[0];

/** Les textes entre guillemets que ce motif trouve, avec une valeur dans chaque trou. */
function found(path: string, pattern: RegExp): string[] {
	return (
		[...read(path).matchAll(pattern)]
			.map(([, text]) => text.replace(/\{[^}]*\}/g, '7'))
			// Un message de plusieurs lignes arrête le démarrage : il reste au terminal.
			.filter((text) => !text.includes('\n'))
	);
}

/** Ce que la fiche d'une extension traduit en anglais. */
function translationsOf(name: string): Record<string, string> {
	const path = new URL(`../../../../extensions/${name}/manifest.json`, import.meta.url);
	return existsSync(path) ? (JSON.parse(readFileSync(path, 'utf8')).translations?.en ?? {}) : {};
}

/** Un message qui n'est qu'un trou est écrit ailleurs. */
const ERRORS = /#\[error\(\s*"(?!\{0\}")([^"]+)"/g;
/** Une phrase entière : une majuscule au début, un point à la fin. */
const SENTENCES = /"([A-ZÉ][^"\n]* [^"\n]*\.)"/g;

const SOURCES: [string, RegExp][] = [
	...[
		'accounts',
		'automations',
		'backups',
		'boards',
		'extensions',
		'online',
		'store',
		'updates'
	].map((name): [string, RegExp] => [`crates/server/src/${name}.rs`, ERRORS]),
	['crates/server/src/api.rs', SENTENCES],
	...['definition', 'trial'].map((name): [string, RegExp] => [
		`crates/automation/src/${name}.rs`,
		ERRORS
	]),
	...['plan', 'home', 'id', 'value', 'device'].map((name): [string, RegExp] => [
		`crates/model/src/${name}.rs`,
		ERRORS
	]),
	...['account', 'manifest', 'mqtt', 'network', 'runtime', 'translations'].map(
		(name): [string, RegExp] => [`crates/extension/src/${name}.rs`, ERRORS]
	),
	['crates/link/src/controls.rs', /(?:error\(|, )"((?:cet|ce|l'|une) ?[^"{\n]*)"/g],
	['crates/link/src/commands.rs', /"([^"\n]*l'[^"\n]*)"/g],
	['crates/matter/src/controller.rs', /ok_or\("([^"]+)"\)/g],
	['crates/server/src/esphome.rs', SENTENCES],
	['crates/server/src/peers.rs', SENTENCES],
	['crates/server/src/tunnel.rs', SENTENCES],
	['crates/extension/src/tunnel.rs', ERRORS],
	...['cast', 'android-tv', 'samsung-tv'].map((name): [string, RegExp] => [
		`crates/${name}/src/controller.rs`,
		/(?:failed\("|Output::Failed\(order, ")([^"]+)"/g
	]),
	['crates/tuya/src/account.rs', /(?:: &str =|fail\((?:&format!\()?)\s*"([^"{]+\.)"/g],
	['crates/eufy/src/account.rs', /const [A-Z]+: &str = "([^"]+\.)";/g],
	[
		'crates/eufy/src/controller.rs',
		/(?:(?:GONE|OFFLINE|SILENT|REFUSED): &str = |return failed\(|Err\(|Output::Failed\(order, )"([^"]+)"/g
	],
	['crates/eufy/src/driver.rs', /(?:UNREACHED|REFUSED|CUT): &str = "([^"]+)"/g],
	['crates/hilo/src/controller.rs', /(?:: &str =|Err\(|ok_or\(|\|_\||\(order,)\s*"([^"]+)"/g],
	[
		'crates/wyze/src/controller.rs',
		/(?:UNREACHABLE: &str =|(?:Lost\([^)]*\)|429\)|Self::Offline|None|self\.expired) =>|Err\(|order, )\s*"((?!Compte|Se )[^"0][^"]+)"/g
	],
	['crates/extension/src/live.rs', /(?:error|Refused)\("([^"{]+)"/g],
	['crates/server/src/cameras.rs', /Refused\("([^"]+)"/g],
	['crates/esphome/src/controller.rs', /(?:ok_or|Err)\("([^"]+)"\)/g],
	['crates/zigbee/src/bridge.rs', /ok_or\("([^"]+)"\)/g]
];

describe('les messages du serveur', () => {
	it.each(SOURCES)('sont traduits : %s', (path, pattern) => {
		const texts = found(path, pattern);
		expect(texts.length).toBeGreaterThan(0);
		// Une extension du magasin peut traduire ses phrases dans sa propre fiche.
		const own = table(translationsOf(path.split('/')[1]));
		expect(
			texts.filter((text) => english(text) === text && translate(text, [own]) === text)
		).toEqual([]);
	});

	it('traduit aussi ce qui est dans un trou', () => {
		expect(english('Demande refusée : il faut au moins une action at line 1 column 9.')).toBe(
			'Request refused: at least one action is needed at line 1 column 9.'
		);
		expect(english("L'automatisation « Volets : nuit » utilise cette scène.")).toBe(
			'The automation “Volets : nuit” uses this scene.'
		);
	});

	it('laisse un texte inconnu tel quel', () => {
		expect(english('pannes en série')).toBe('pannes en série');
	});

	it('traduit les fiches des extensions livrées', () => {
		for (const name of [
			'automation',
			'cloudflare',
			'energy',
			'esphome',
			'history',
			'matter',
			'zigbee'
		]) {
			const { description } = JSON.parse(read(`extensions/${name}/manifest.json`));
			expect(english(description), name).not.toBe(description);
		}
	});
});

describe("les textes d'une extension", () => {
	afterEach(() => brought.follow(-1, async () => ({})));

	it('se traduisent par sa propre fiche', async () => {
		const phrases = { 'le robot a refusé ({code})': 'the robot refused ({code})' };
		await brought.follow(1, async () => phrases);
		expect(english('le robot a refusé (12)')).toBe('the robot refused (12)');
		// Une extension peut aussi être écrite dans une autre langue que le français.
		expect(said('le robot a refusé (12)')).toBe('the robot refused (12)');
	});

	it('ne changent pas ce que dit Genkano', async () => {
		await brought.follow(1, async () => ({ 'Mot de passe': 'Anything' }));
		expect(english('Mot de passe')).toBe('Password');
	});

	it('se relisent après un échec', async () => {
		await brought.follow(1, () => Promise.reject(new Error('coupure')));
		await brought.follow(1, async () => ({ Aspiration: 'Suction' }));
		expect(english('Aspiration')).toBe('Suction');
	});

	it('se lisent dans le magasin avant son installation', () => {
		const translations = { fr: { Vacuum: 'Aspirateur' } };
		expect(introduced({ shipped: false, translations }, 'Vacuum')).toBe('Aspirateur');
		expect(introduced({ shipped: false }, 'Vacuum')).toBe('Vacuum');
	});
});
