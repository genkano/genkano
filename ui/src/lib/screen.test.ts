import { describe, expect, it } from 'vitest';
import { emptyHome } from './live';
import type { ExtensionScreen, ScreenPage } from './model';
import { addressOf, changed, requestOf, screensOf, settingsOf, wantedScreen } from './screen';

const energy: ExtensionScreen = {
	extension: 'energy',
	name: 'Énergie',
	shipped: true,
	id: 'energy',
	title: 'Énergie',
	icon: 'energy',
	needs: 'consumption'
};

describe('écrans d’extensions', () => {
	it('se cachent sans appareil utile', () => {
		const live = emptyHome();
		live.screens = [energy, { ...energy, id: 'other', needs: null }];
		expect(screensOf(live).map(({ id }) => id)).toEqual(['other']);
		live.home.devices = [{ id: 'a', name: 'A', placement: null, capabilities: ['consumption'] }];
		expect(screensOf(live)).toHaveLength(2);
	});

	it('gardent leurs réglages dans l’adresse', () => {
		const settings = { screen: 'a&b', extension: 'é\nf', empty: '' };
		const { searchParams } = new URL(addressOf(energy, settings), 'http://maison');
		expect(wantedScreen(searchParams)).toEqual({ extension: 'energy', id: 'energy' });
		expect(settingsOf(searchParams)).toEqual({ screen: 'a&b', extension: 'é\nf' });
		expect(requestOf(energy, { span: 'week', back: '' })).toMatch(
			/^extensions\/energy\/screens\/energy\?zone=[^&]+&span=week$/
		);
		// Une adresse écrite à la main ne vise que les extensions.
		expect(requestOf({ extension: '../plan', id: '?' }, {})).toMatch(
			/^extensions\/\.\.%2Fplan\/screens\/%3F\?/
		);
	});

	it('gardent ce que l’extension a choisi', () => {
		const page = { settings: { shown: 'a\nb', add: '' } } as Partial<ScreenPage> as ScreenPage;
		expect(changed({ period: 'week', add: 'b' }, page, { add: 'c' })).toEqual({
			period: 'week',
			shown: 'a\nb',
			add: 'c'
		});
	});
});
