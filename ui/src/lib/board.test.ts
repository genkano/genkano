import { describe, expect, it } from 'vitest';
import { canChange, canGrow, cardName, choicesOf, isWide, move, type Known } from './board';
import type { Card } from './model';

const known: Known = {
	home: {
		floors: [
			{
				id: 'rdc',
				name: 'Rez-de-chaussée',
				width: 400,
				length: 400,
				rooms: [{ id: 'salon', name: 'Salon', area: { x: 0, y: 0, width: 400, length: 400 } }]
			}
		],
		devices: [
			{
				id: 'lustre',
				name: 'Lustre',
				placement: { room: 'salon', position: { x: 1, y: 1 } },
				capabilities: ['power', 'brightness']
			},
			{ id: 'climat', name: 'Climat', placement: null, capabilities: ['temperature', 'humidity'] }
		]
	},
	scenes: [{ id: 3, name: 'Soirée', commands: [] }],
	cards: [
		{ extension: 'meteo', name: 'Météo', id: 'jour', title: 'Dehors', lines: [], buttons: [] }
	]
};
const lamp: Card = { card: 'device', device: 'lustre', full: false };

describe('tableaux de bord', () => {
	it('propose tout ce que la maison contient', () => {
		const choices = choicesOf(known).map(({ label, choices }) => [
			label,
			...choices.map(({ name }) => name)
		]);
		expect(choices).toEqual([
			['Appareil', 'Lustre, Salon', 'Climat'],
			['Pièce', 'Salon'],
			['Scène', 'Soirée'],
			['Courbe', 'Température, Climat', 'Humidité, Climat'],
			['Étage', 'Rez-de-chaussée'],
			['Extension', 'Dehors, Météo']
		]);
		expect(choicesOf({ home: { floors: [], devices: [] }, scenes: [], cards: [] })).toEqual([]);
	});

	it('ne propose plus un appareil masqué, mais garde sa carte', () => {
		const devices = known.home.devices.map((device) => ({ ...device, hidden: true }));
		const home = { ...known.home, devices };
		const labels = choicesOf({ ...known, home }).map(({ label }) => label);
		expect(labels).toEqual(['Pièce', 'Scène', 'Étage', 'Extension']);
		expect(cardName(lamp, { ...known, home })).toBe('Lustre');
	});

	it('chaque carte proposée a un nom', () => {
		for (const { choices } of choicesOf(known)) {
			for (const { card } of choices) expect(cardName(card, known)).toBeTruthy();
		}
	});

	it('dit ce qui a disparu', () => {
		expect(cardName({ card: 'scene', scene: 9 }, known)).toBeUndefined();
		expect(cardName({ card: 'extension', extension: 'meteo', id: 'nuit' }, known)).toBeUndefined();
		expect(cardName({ ...lamp, device: 'parti' }, known)).toBeUndefined();
		expect(
			cardName({ card: 'curve', device: 'lustre', capability: 'humidity', period: 'day' }, known)
		).toBeUndefined();
	});

	it('seul un appareil qui se règle peut s’agrandir', () => {
		expect(canGrow(lamp, known)).toBe(true);
		expect(canGrow({ ...lamp, device: 'climat' }, known)).toBe(false);
		expect(canGrow({ card: 'room', room: 'salon' }, known)).toBe(false);
		expect([isWide(lamp), isWide({ ...lamp, full: true })]).toEqual([false, true]);
	});

	it('déplace une carte sans la perdre', () => {
		const items = ['a', 'b', 'c'];
		move(items, 0, 2);
		expect(items).toEqual(['b', 'c', 'a']);
		move(items, 0, -1);
		move(items, 2, 3);
		expect(items).toEqual(['b', 'c', 'a']);
	});

	it('un membre ne change pas un tableau de la maison', () => {
		const board = { name: 'a', shared: true, cards: [] };
		expect(canChange(board, false)).toBe(false);
		expect(canChange(board, true)).toBe(true);
		expect(canChange({ ...board, shared: false }, false)).toBe(true);
	});
});
