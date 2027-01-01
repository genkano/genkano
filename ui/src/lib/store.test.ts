import { describe, expect, it } from 'vitest';
import type { Offer } from './model';
import { find, onShelf } from './store';

const offer = (id: string, name: string, description: string, part: Partial<Offer> = {}) =>
	({ id, name, description, shipped: false, installed: null, newer: false, ...part }) as Offer;

const offers = [
	offer('zigbee', 'Zigbee', 'Relie les appareils Zigbee par Zigbee2MQTT.', { shipped: true }),
	offer('energy', 'Énergie', 'Montre ce que consomme la maison.', {
		shipped: true,
		installed: '0.1.0'
	}),
	offer('samsung-tv', 'Samsung TV', 'Règle le volume des téléviseurs Samsung.'),
	offer('cast', 'Google Cast', 'Règle le volume des téléviseurs et des enceintes.'),
	offer('heat-shield', 'Volets fraîcheur', 'Ferme les volets quand il fait chaud.', {
		installed: '0.1.0',
		newer: true
	}),
	offer('tele', 'Télé', 'Une télécommande.', { installed: '1.0.0' })
];
const ids = (found: Offer[]) => found.map(({ id }) => id);

describe('la recherche du magasin', () => {
	it('montre tout sans mot, ce qui reste à faire devant', () => {
		const all = ['heat-shield', 'cast', 'samsung-tv', 'energy', 'tele', 'zigbee'];
		expect(ids(find(offers, ''))).toEqual(all);
		expect(ids(find(offers, ' - '))).toEqual(all);
	});

	it('ignore les accents, les majuscules et le pluriel', () => {
		expect(ids(find(offers, 'ENERGIE'))).toEqual(['energy']);
		expect(ids(find(offers, 'fraicheurs'))).toEqual(['heat-shield']);
		expect(ids(find(offers, 'enceinte'))).toEqual(['cast']);
	});

	it('demande tous les mots, dans n’importe quel ordre', () => {
		expect(ids(find(offers, 'volume samsung'))).toEqual(['samsung-tv']);
		expect(find(offers, 'samsung volets')).toEqual([]);
	});

	it('place devant celles qui portent le mot dans leur nom', () => {
		expect(ids(find(offers, 'tele'))).toEqual(['tele', 'cast', 'samsung-tv']);
	});
});

describe('les rayons du magasin', () => {
	it('séparent ce qui est installé de ce qui peut l’être', () => {
		expect(onShelf(offers, 'all')).toHaveLength(6);
		expect(ids(onShelf(offers, 'new'))).toEqual(['samsung-tv', 'cast']);
		expect(ids(onShelf(offers, 'installed'))).toEqual(['energy', 'heat-shield', 'tele']);
	});
});
