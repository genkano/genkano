import { readdirSync, readFileSync } from 'node:fs';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { en } from './en';
import { pick, t } from './index';

const root = new URL('../../', import.meta.url);

/** Tout le code de l'interface, sauf la traduction elle-même. */
const code = readdirSync(root, { recursive: true, encoding: 'utf8' })
	.filter((path) => /\.(ts|svelte)$/.test(path) && !/i18n|test\.ts$|demo/.test(path))
	.map((path) => readFileSync(new URL(path, root), 'utf8').replace(/\\u00a0/g, '\u00a0'))
	.join('\n');

const names = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map(([, name]) => name).sort();

describe('le dictionnaire', () => {
	it('garde les mêmes valeurs dans les deux langues', () => {
		for (const [french, english] of Object.entries(en)) {
			expect(names(english), french).toEqual(names(french));
			expect(english.startsWith(' '), french).toBe(french.startsWith(' '));
		}
	});

	it('ne garde aucune phrase que l’interface n’écrit plus', () => {
		const unused = Object.keys(en).filter((key) => !code.includes(`'${key}'`));
		expect(unused).toEqual([]);
	});
});

describe('la langue de l’écran', () => {
	it.each([
		['en', ['fr-CA'], 'en'],
		[null, ['en-GB', 'fr'], 'en'],
		[null, ['fr-CA', 'en'], 'fr'],
		[null, ['de', 'en-US', 'fr'], 'en'],
		[null, ['de'], 'fr'],
		['klingon', ['en'], 'en']
	])('choix %s, navigateur %s : %s', (chosen, preferred, expected) => {
		expect(pick(chosen, preferred)).toBe(expected);
	});

	it('remplit une phrase et cache son contexte', () => {
		expect(t('Supprimer {name}', { name: 'Alice' })).toBe('Supprimer Alice');
		expect(t('à|at')).toBe('à');
	});
});

describe('en anglais', () => {
	afterEach(() => {
		vi.unstubAllGlobals();
		vi.resetModules();
	});

	it('le pluriel et l’heure suivent la langue', async () => {
		vi.stubGlobal('document', { documentElement: {} });
		vi.stubGlobal('localStorage', { getItem: () => 'en' });
		vi.stubGlobal('navigator', { languages: ['en-US'] });
		vi.resetModules();
		const { several } = await import('./index');
		expect([0, 1, 2].map(several)).toEqual([true, false, true]);
		const { clock } = await import('../wall');
		expect(clock(new Date(2026, 11, 30, 18, 5).getTime())).toEqual({
			time: '6:05',
			date: 'Wednesday, December 30'
		});
	});

	it('une automatisation se lit comme une phrase', async () => {
		vi.stubGlobal('document', { documentElement: {} });
		vi.stubGlobal('localStorage', { getItem: () => 'en' });
		vi.stubGlobal('navigator', { languages: ['en-US'] });
		vi.resetModules();
		const { sentence } = await import('../automation');
		const { default: home } = await import('../demo/home.json');
		const device = home.home.devices.find(({ id }) => id === 'cuisine.plafonnier');
		expect(device).toBeDefined();
		const names = { home: home.home, scenes: [] } as unknown as Parameters<typeof sentence>[1];
		const lamp = { device: 'cuisine.plafonnier' };
		expect(
			sentence(
				{
					name: 'Soir',
					enabled: true,
					mode: { type: 'single' },
					triggers: [
						{ on: 'sun', event: 'sunset', offset_min: -30, days: ['monday', 'tuesday'] },
						{
							on: 'state',
							device: 'cuisine.climat',
							test: { comparison: 'below', capability: 'temperature', value: 185 },
							held_s: 120
						}
					],
					conditions: [
						{ if: 'sun', up: false },
						{ if: 'not', condition: { if: 'presence', home: false } }
					],
					actions: [
						{ do: 'command', ...lamp, command: 'set_brightness', value: 40 },
						{ do: 'wait', seconds: 60 },
						{ do: 'command', ...lamp, command: 'set_power', value: false }
					]
				},
				names
			).replaceAll('\u00a0', ' ')
		).toBe(
			'When it is 30 minutes before sunset on Monday and Tuesday or when Capteur de climat (Cuisine) reaches a temperature below 18.5 °C for 2 minutes, if the sun is down and it is not true that the house is empty, set the brightness of Plafonnier (Cuisine) to 40%, wait 1 minute then turn off Plafonnier (Cuisine).'
		);
	});
});
