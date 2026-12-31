import { t } from './i18n';
import { moment } from './format';
import type { Node } from './model';

/** Ce qui ne va pas avec un appareil, et quoi faire. Vide si tout va bien. */
export function concerns({ health, progress, devices }: Node, now = new Date()): string[] {
	// Un appareil qui attend son code le dit déjà.
	if (progress === 'joining' || progress === 'needs_code') return [];
	const { silent, last_heard_ms, battery, weak_battery, weak_link } = health;
	const list = [];
	if (silent) {
		const since =
			last_heard_ms === null ? '' : t(' depuis {moment}', { moment: moment(last_heard_ms, now) });
		list.push(t('Muet{since}. Vérifie sa pile ou son alimentation.', { since }));
	}
	if (weak_battery) {
		const where = battery === null && devices.length > 1 ? t(' dans un de ses appareils') : '';
		list.push(
			t('Pile à changer{value}.', {
				value: battery === null ? where : t(', il reste {battery}\u00a0%', { battery })
			})
		);
	}
	if (weak_link) {
		list.push(
			t(
				'Lien radio fragile. Un appareil Zigbee branché au secteur, placé entre lui et le coordinateur, peut l’aider.'
			)
		);
	}
	return list;
}
