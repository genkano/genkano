import { t } from './i18n';
import { said } from './i18n/phrases';
import type { Capability, Device, Extension, OnlineAccount, Permissions } from './model';

/** Ce que contient chaque capacité, pour la personne qui l'accorde. */
const SEEN: Record<Capability, string> = {
	power: t('ce qui est allumé'),
	brightness: t('la luminosité des lampes'),
	color_temperature: t('le blanc des lampes'),
	color: t('la couleur des lampes'),
	cover_position: t('l’ouverture des volets'),
	target_temperature: t('les consignes de chauffage'),
	heating_mode: t('le mode du chauffage'),
	heating: t('les radiateurs qui chauffent'),
	lock: t('les serrures ouvertes ou fermées'),
	lock_jammed: t('les serrures bloquées'),
	temperature: t('les températures'),
	humidity: t('l’humidité'),
	occupancy: t('la présence dans les pièces'),
	contact: t('les portes et fenêtres ouvertes'),
	smoke: t('les détecteurs de fumée'),
	carbon_monoxide: t('les détecteurs de monoxyde de carbone'),
	water_leak: t('les fuites d’eau'),
	illuminance: t('la clarté des pièces'),
	consumption: t('la consommation électrique'),
	battery: t('le niveau des piles'),
	playing: t('ce qui est en lecture'),
	volume: t('le volume des téléviseurs et des enceintes'),
	vacuum: t('ce que font les aspirateurs')
};

/** Un capteur n'a pas de commande. */
const DONE: Partial<Record<Capability, string>> = {
	power: t('allumer et éteindre'),
	brightness: t('régler la luminosité'),
	color_temperature: t('régler le blanc des lampes'),
	color: t('changer la couleur des lampes'),
	cover_position: t('ouvrir et fermer les volets'),
	target_temperature: t('régler le chauffage'),
	heating_mode: t('changer le mode du chauffage'),
	lock: t('verrouiller et déverrouiller les serrures'),
	playing: t('lancer et arrêter la lecture'),
	volume: t('régler le volume'),
	vacuum: t('lancer et arrêter les aspirateurs')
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

/** Comment la personne relie un compte. */
function linkingOf(account: OnlineAccount): string {
	const { service } = account;
	if (account.own) return t('ton compte {service}, relié par l’extension elle-même', { service });
	const page = account.form ? account.form.login.url : account.authorize;
	return t('ton compte {service}, relié sur {site}', { service, site: new URL(page).hostname });
}

/** Ce qui compte dans l'accord : les textes d'une extension peuvent changer sans lui. */
function essence(account: OnlineAccount | undefined): string | undefined {
	return JSON.stringify(account?.own ? [account.service] : account);
}

/** Une adresse d'Internet, sans ce qui va de soi. */
function siteOf(address: string): string {
	const site = address.replace(/^(https|tls):\/\//, '');
	return site.startsWith('*.') ? t('tous les sites de {site}', { site: site.slice(2) }) : site;
}

/** Les permissions demandées, en clair, sans les groupes vides. */
export function rightsOf({
	permissions,
	granted
}: Pick<Extension, 'permissions'> & Partial<Pick<Extension, 'granted'>>): Rights[] {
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
		t('Voir'),
		'read',
		(one) => SEEN[one],
		(one) => one === 'occupancy' || one === 'lock'
	);
	if (permissions.place) {
		seen.rights.push({
			key: 'place',
			text: t('l’endroit de la maison, à 10 km près'),
			fresh: known !== undefined && !known.place,
			serious: true
		});
	}
	if (permissions.history) {
		seen.rights.push({
			key: 'history',
			text: t('le passé de ces mesures'),
			// Un accord donné par une version plus ancienne n'en dit rien.
			fresh: known !== undefined && !known.history,
			serious: false
		});
	}
	return [
		seen,
		group(
			t('Commander'),
			'control',
			(one) => DONE[one] ?? one,
			(one) => one === 'lock'
		),
		group(t('Échanger des données avec'), 'network', siteOf, (one) => one.startsWith('http:')),
		group(
			t('Lire et écrire sur le courtier MQTT'),
			'mqtt',
			(one) => one,
			() => true
		),
		{
			title: t('Piloter par le serveur Matter'),
			rights: permissions.matter
				? [
						{
							key: 'matter',
							text: t('tous les appareils Matter, serrures comprises'),
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh: known !== undefined && !known.matter,
							serious: true
						}
					]
				: []
		},
		{
			title: t('Relier par le réseau de la maison'),
			rights: permissions.esphome
				? [
						{
							key: 'esphome',
							text: t('les appareils ESPHome, dont les écrans commandent ce que tu choisis'),
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh: known !== undefined && !known.esphome,
							serious: true
						}
					]
				: []
		},
		{
			title: t('Joindre par Bluetooth'),
			rights: permissions.bluetooth
				? [
						{
							key: 'bluetooth',
							text: t('les appareils Bluetooth que tu ajoutes, et eux seuls'),
							// Un accord donné pour d'autres fabricants n'en dit rien.
							fresh:
								known !== undefined &&
								JSON.stringify(known.bluetooth ?? null) !== JSON.stringify(permissions.bluetooth),
							serious: false
						}
					]
				: []
		},
		{
			title: t('Joindre dans la maison'),
			rights: permissions.local
				? [
						{
							key: 'local',
							text: t('les appareils « {service} » que tu ajoutes, et eux seuls', {
								service: [
									permissions.local.service.replace(/^_|\._tcp$/g, ''),
									permissions.local.maker,
									permissions.local.model
								]
									.filter(Boolean)
									.join(' ')
							}),
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh:
								known !== undefined &&
								JSON.stringify(known.local ?? null) !== JSON.stringify(permissions.local),
							serious: false
						},
						...(permissions.local.announced
							? [
									{
										key: 'announced',
										text: t(
											'leur parler sur le port qu’ils annoncent, avec son propre chiffrement'
										),
										fresh: known !== undefined && !known.local?.announced,
										serious: false
									}
								]
							: []),
						...(permissions.local.clear?.length
							? [
									{
										key: 'clear',
										text: t('leur parler en partie sans chiffrement'),
										fresh: known !== undefined && !known.local?.clear?.length,
										serious: false
									}
								]
							: []),
						...(permissions.local.wake
							? [
									{
										key: 'wake',
										text: t('les réveiller quand ils sont en veille'),
										fresh: known !== undefined && !known.local?.wake,
										serious: false
									}
								]
							: [])
					]
				: []
		},
		{
			title: t('Agir avec un compte en ligne'),
			rights: permissions.account
				? [
						{
							key: 'account',
							text: linkingOf(permissions.account),
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh: known !== undefined && essence(known.account) !== essence(permissions.account),
							serious: true
						},
						...(permissions.account.stream
							? [
									{
										key: 'stream',
										text: t('une connexion ouverte avec {site} et ses sous-domaines', {
											site: new URL(permissions.account.stream).hostname
										}),
										fresh:
											known !== undefined && known.account?.stream !== permissions.account.stream,
										serious: false
									}
								]
							: [])
					]
				: []
		},
		{
			title: t('Ouvrir à Internet'),
			rights: permissions.tunnel
				? [
						{
							key: 'tunnel',
							text: t('la maison, sous le nom de domaine que tu choisis'),
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh: known !== undefined && !known.tunnel,
							serious: true
						}
					]
				: []
		},
		{
			title: t('Montrer en direct'),
			rights: permissions.live?.length
				? [
						{
							key: 'live',
							text: t(
								'l’image de ses caméras, mises en relation par {servers}. Genkano n’enregistre rien.',
								{ servers: permissions.live.map((one) => new URL(one).hostname).join(', ') }
							),
							fresh:
								known !== undefined && !permissions.live.every((one) => known.live?.includes(one)),
							serious: false
						}
					]
				: []
		},
		{
			title: t('Exécuter'),
			rights: permissions.automation
				? [
						{
							key: 'automation',
							text: t(
								'les automatisations, donc voir toute la maison et commander tous ses appareils, serrures comprises'
							),
							// Un accord donné par une version plus ancienne n'en dit rien.
							fresh: known !== undefined && !known.automation,
							serious: true
						}
					]
				: []
		},
		{
			title: t('Apporter'),
			rights: permissions.provide
				? [
						{
							key: 'provide',
							text: t('ses propres appareils'),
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
	const { read, network, mqtt, matter, esphome, local, bluetooth, place, automation } = permissions;
	const knows =
		read.length > 0 ||
		mqtt.length > 0 ||
		matter ||
		esphome ||
		local ||
		bluetooth ||
		place ||
		automation;
	return Boolean(knows) && network.length > 0;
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
				? t('Arrêtée : cette version demande de nouvelles permissions')
				: t('Attend ton accord');
		case 'stopped':
			return t('Arrêtée');
		case 'outdated':
			return t('Arrêtée : cette version ne convient plus à Genkano');
		case 'starting':
			return t('Démarre');
		case 'running':
			return t('En marche');
		case 'fallen': {
			const { reason, retry_s } = extension;
			const wait = retry_s < 60 ? `${retry_s}\u00a0s` : `${Math.round(retry_s / 60)}\u00a0min`;
			return t('En panne : {reason}. Nouvel essai après {wait}.', { reason: said(reason), wait });
		}
	}
}
