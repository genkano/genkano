import { describe, expect, it } from 'vitest';
import { concerns } from './health';
import type { Node } from './model';

const now = new Date(2026, 11, 28, 18, 0);

function node(health: Partial<Node['health']>, progress: Node['progress'] = 'ready'): Node {
	const well = {
		silent: false,
		last_heard_ms: null,
		battery: null,
		weak_battery: false,
		weak_link: false
	};
	return {
		address: '0x1',
		name: 'a',
		product: null,
		progress,
		devices: [],
		health: { ...well, ...health }
	};
}

describe('santé d’un appareil', () => {
	it('ne dit rien quand tout va bien', () => {
		expect(concerns(node({ battery: 80 }), now)).toEqual([]);
		expect(concerns(node({ silent: true }, 'joining'), now)).toEqual([]);
	});

	it('dit depuis quand un appareil est muet', () => {
		const last_heard_ms = new Date(2026, 11, 28, 9, 5).getTime();
		expect(concerns(node({ silent: true, last_heard_ms }), now)[0]).toMatch(/^Muet depuis 09:05\./);
		expect(concerns(node({ silent: true, last_heard_ms }), new Date(2026, 11, 30))[0]).toMatch(
			/^Muet depuis le 28 décembre à 09:05\./
		);
		expect(concerns(node({ silent: true }), now)[0]).toMatch(/^Muet\./);
	});

	it('donne la charge d’une pile faible si elle est mesurée', () => {
		expect(concerns(node({ weak_battery: true, battery: 8 }), now)).toEqual([
			'Pile à changer, il reste 8\u00a0%.'
		]);
		expect(concerns(node({ weak_battery: true }), now)).toEqual(['Pile à changer.']);
		expect(concerns(node({ weak_battery: true, weak_link: true }), now)).toHaveLength(2);
	});
});
