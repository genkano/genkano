import type { Capability, Device, Extension, Permissions } from './model';

/** Ce que contient chaque capacité, pour la personne qui l'accorde. */
const SEEN: Record<Capability, string> = {
	power: 'ce qui est allumé',
	brightness: 'la luminosité des lampes',
	color_temperature: 'la couleur des lampes',
	cover_position: 'l’ouverture des volets',
	target_temperature: 'les consignes de chauffage',
	heating_mode: 'le mode du chauffage',
	heating: 'les radiateurs qui chauffent',
	lock: 'les serrures ouvertes ou fermées',
	lock_jammed: 'les serrures bloquées',
	temperature: 'les températures',
	humidity: 'l’humidité',
	occupancy: 'la présence dans les pièces',
	contact: 'les portes et fenêtres ouvertes',
	smoke: 'les détecteurs de fumée',
	carbon_monoxide: 'les détecteurs de monoxyde de carbone',
	water_leak: 'les fuites d’eau',
	illuminance: 'la clarté des pièces',
	consumption: 'la consommation électrique',
	battery: 'le niveau des piles'
};

/** Un capteur n'a pas de commande. */
const DONE: Partial<Record<Capability, string>> = {
	power: 'allumer et éteindre',
	brightness: 'régler la luminosité',
	color_temperature: 'changer la couleur des lampes',
	cover_position: 'ouvrir et fermer les volets',
	target_temperature: 'régler le chauffage',
	heating_mode: 'changer le mode du chauffage',
	lock: 'verrouiller et déverrouiller les serrures'
};

export interface Right {
	key: string;
	text: string;
	/** Absent du dernier accord. */
	fresh: boolean;
	/** Mérite un second regard. */
	serious: boolean;
}

export interface Rights {
	title: string;
	rights: Right[];
}

/** Les permissions demandées, en clair, sans les groupes vides. */
export function rightsOf({ permissions, granted }: Extension): Rights[] {
	const known = granted?.permissions;
	const group = <K extends 'read' | 'control' | 'network' | 'mqtt'>(
		title: string,
		kind: K,
		text: (one: Permissions[K][number]) => string,
		serious: (one: Permissions[K][number]) => boolean
	): Rights => ({
		title,
		rights: (permissions[kind] as Permissions[K][number][]).map((one) => ({
			key: one,
			text: text(one),
			fresh: known !== undefined && !(known[kind] as Permissions[K][number][]).includes(one),
			serious: serious(one)
		}))
	});
	const seen = group(
		'Voir',
		'read',
		(one) => SEEN[one],
		(one) => one === 'occupancy' || one === 'lock'
	);
	if (permissions.place) {
		seen.rights.push({
			key: 'place',
			text: 'l’endroit de la maison, à 10 km près',
			fresh: known !== undefined && !known.place,
			serious: true
		});
	}
	if (permissions.history) {
		seen.rights.push({
			key: 'history',
			text: 'le passé de ces mesures',
			// Un accord donné par une version plus ancienne n'en dit rien.
			fresh: known !== undefined && !known.history,
			serious: false
		});
	}
	return [
		seen,
		group(
			'Commander',
			'control',
			(one) => DONE[one] ?? one,
			(one) => one === 'lock'
		),
		group(
			'Échanger des données avec',
			'network',
			(one) => one.replace(/^https:\/\//, ''),
			(one) => one.startsWith('http:')
		),
		group(
			'Lire et écrire sur le courtier MQTT',
			'mqtt',
			(one) => one,
			() => true
		),
		{
			title: 'Piloter par le serveur Matter',
			rights: permissions.matter
				? [
						{
							key: 'matter',
							text: 'tous les appareils Matter, serrures comprises',
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh: known !== undefined && !known.matter,
							serious: true
						}
					]
				: []
		},
		{
			title: 'Exécuter',
			rights: permissions.automation
				? [
						{
							key: 'automation',
							text: 'les automatisations, donc voir toute la maison et commander tous ses appareils, serrures comprises',
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh: known !== undefined && !known.automation,
							serious: true
						}
					]
				: []
		},
		{
			title: 'Apporter',
			rights: permissions.provide
				? [
						{
							key: 'provide',
							text: 'ses propres appareils',
							fresh: known !== undefined && !known.provide,
							serious: false
						}
					]
				: []
		}
	].filter(({ rights }) => rights.length > 0);
}

/** Ce qu'elle voit peut sortir de la maison. */
export function leaks(permissions: Permissions): boolean {
	const { read, network, mqtt, matter, place, automation } = permissions;
	const knows = read.length > 0 || mqtt.length > 0 || matter || place || automation;
	return knows && network.length > 0;
}

/** Les appareils que ces permissions concernent. */
export function concerned({ read, control }: Permissions, devices: Device[]): Device[] {
	const asked = new Set([...read, ...control]);
	return devices.filter(({ capabilities }) => capabilities.some((one) => asked.has(one)));
}

/** L'état d'une extension en une phrase. */
export function stateOf(extension: Extension): string {
	switch (extension.status) {
		case 'to_accept':
			return extension.granted
				? 'Arrêtée : cette version demande de nouvelles permissions'
				: 'Attend ton accord';
		case 'stopped':
			return 'Arrêtée';
		case 'starting':
			return 'Démarre';
		case 'running':
			return 'En marche';
		case 'fallen': {
			const { reason, retry_s } = extension;
			const wait = retry_s < 60 ? `${retry_s}\u00a0s` : `${Math.round(retry_s / 60)}\u00a0min`;
			return `En panne : ${reason}. Nouvel essai après ${wait}.`;
		}
	}
}
