import { moment } from './format';
import type { Node } from './model';

/** Ce qui ne va pas avec un appareil, et quoi faire. Vide si tout va bien. */
export function concerns({ health, progress, devices }: Node, now = new Date()): string[] {
	if (progress === 'joining') return [];
	const { silent, last_heard_ms, battery, weak_battery, weak_link } = health;
	const list = [];
	if (silent) {
		const since = last_heard_ms === null ? '' : ` depuis ${moment(last_heard_ms, now)}`;
		list.push(`Muet${since}. Vérifie sa pile ou son alimentation.`);
	}
	if (weak_battery) {
		const where = battery === null && devices.length > 1 ? ' dans un de ses appareils' : '';
		list.push(`Pile à changer${battery === null ? where : `, il reste ${battery}\u00a0%`}.`);
	}
	if (weak_link) {
		list.push(
			'Lien radio fragile. Un appareil Zigbee branché au secteur, placé entre lui et le coordinateur, peut l’aider.'
		);
	}
	return list;
}
