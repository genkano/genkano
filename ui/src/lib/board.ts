import { t } from './i18n';
import { measuresOf } from './history';
import type { Board, Card, ExtensionCard, Numbered, Period, Scene, Snapshot } from './model';
import { shownOf } from './live';
import { controlIcon } from './room';

/** Ce que les cartes d'un tableau peuvent montrer. */
export interface Known {
	home: Snapshot['home'];
	scenes: Numbered<Scene>[];
	/** Ce que montrent les extensions en marche. */
	cards: ExtensionCard[];
}

export const PERIODS: { value: Period; name: string }[] = [
	{ value: 'day', name: t('Jour') },
	{ value: 'week', name: t('Semaine') },
	{ value: 'month', name: t('Mois') }
];

/** Le nom de ce qu'une carte montre, ou `undefined` si cela n'existe plus. */
export function cardName(card: Card, { home, scenes, cards }: Known): string | undefined {
	const device = 'device' in card ? home.devices.find(({ id }) => id === card.device) : undefined;
	switch (card.card) {
		case 'device':
			return device?.name;
		case 'curve':
			return (
				device &&
				measuresOf([device]).find(({ capability }) => capability === card.capability)?.label
			);
		case 'room':
			return home.floors.flatMap(({ rooms }) => rooms).find(({ id }) => id === card.room)?.name;
		case 'scene':
			return scenes.find(({ id }) => id === card.scene)?.name;
		case 'floor':
			return home.floors.find(({ id }) => id === card.floor)?.name;
		case 'extension':
			return cards.find(({ extension, id }) => extension === card.extension && id === card.id)
				?.title;
	}
}

/** Une carte large montre un réglage complet, une courbe ou un étage. */
export function isWide(card: Card): boolean {
	return card.card === 'curve' || card.card === 'floor' || (card.card === 'device' && card.full);
}

/** Une carte d'extension prend deux colonnes, et la hauteur de ses lignes. */
export function isBroad(card: Card): boolean {
	return card.card === 'extension';
}

/** La carte peut montrer tous les réglages de son appareil. */
export function canGrow(card: Card, { home }: Known): boolean {
	if (card.card !== 'device') return false;
	const device = home.devices.find(({ id }) => id === card.device);
	return !!device && !!controlIcon(device);
}

export interface Choices {
	label: string;
	choices: { name: string; card: Card }[];
}

/**
 * Tout ce qui peut s'ajouter à un tableau, par sorte de carte. Un appareil masqué ne se
 * propose plus, mais la carte qui le montre déjà reste.
 */
export function choicesOf({ home, scenes, cards }: Known): Choices[] {
	const rooms = home.floors.flatMap((floor) => floor.rooms);
	const place = (id: string) => {
		const room = home.devices.find((device) => device.id === id)?.placement?.room;
		const name = rooms.find((known) => known.id === room)?.name;
		return name ? `, ${name}` : '';
	};
	const devices = shownOf({ home });
	const all: Choices[] = [
		{
			label: t('Appareil'),
			choices: devices.map(({ id, name }) => ({
				name: name + place(id),
				card: { card: 'device', device: id, full: false }
			}))
		},
		{
			label: t('Pièce'),
			choices: rooms.map(({ id, name }) => ({ name, card: { card: 'room', room: id } }))
		},
		{
			label: t('Scène'),
			choices: scenes.map(({ id, name }) => ({ name, card: { card: 'scene', scene: id } }))
		},
		{
			label: t('Courbe'),
			choices: measuresOf(devices).map(({ device, capability, label }) => ({
				name: label + place(device),
				card: { card: 'curve', device, capability, period: 'day' }
			}))
		},
		{
			label: t('Étage'),
			choices: home.floors.map(({ id, name }) => ({ name, card: { card: 'floor', floor: id } }))
		},
		{
			label: t('Extension'),
			choices: cards.map(({ extension, name, id, title }) => ({
				name: `${title}, ${name}`,
				card: { card: 'extension', extension, id }
			}))
		}
	];
	return all.filter(({ choices }) => choices.length > 0);
}

/** Déplace un élément, sans sortir de la liste. */
export function move<T>(items: T[], from: number, to: number): void {
	if (to < 0 || to >= items.length || from === to) return;
	items.splice(to, 0, ...items.splice(from, 1));
}

/** Un membre ne change que ses propres tableaux. */
export function canChange(board: Board, admin: boolean): boolean {
	return admin || !board.shared;
}
