import { describe, expect, it } from 'vitest';
import { concerned, leaks, rightsOf, stateOf } from './extension';
import type { Capability, Device, Extension, Permissions } from './model';

const permissions: Permissions = {
	read: ['temperature', 'occupancy'],
	control: ['lock'],
	network: ['https://api.example.com', 'http://192.168.1.4'],
	place: false,
	history: false,
	automation: false,
	mqtt: [],
	matter: false,
	esphome: false,
	local: null,
	tunnel: false,
	provide: false
};

function extension(part: object = {}): Extension {
	return {
		id: 'essai',
		name: 'Essai',
		version: '1.0.0',
		description: '',
		permissions,
		granted: null,
		enabled: false,
		shipped: false,
		status: 'to_accept',
		...part
	} as Extension;
}

describe('permissions d’une extension', () => {
	it('se lisent en clair, les plus sensibles à part', () => {
		const groups = rightsOf(extension());
		expect(groups.map(({ title }) => title)).toEqual([
			'Voir',
			'Commander',
			'Échanger des données avec'
		]);
		expect(groups[0]?.rights.map(({ serious }) => serious)).toEqual([false, true]);
		expect(groups[1]?.rights[0]).toMatchObject({
			text: 'verrouiller et déverrouiller les serrures',
			serious: true
		});
		expect(groups[2]?.rights.map(({ text }) => text)).toEqual([
			'api.example.com',
			'http://192.168.1.4'
		]);
		expect(
			rightsOf(
				extension({
					permissions: { ...permissions, read: [], control: [], network: [] }
				})
			)
		).toEqual([]);
	});

	it('montrent ce qu’une mise à jour ajoute', () => {
		const before = { ...permissions, read: ['temperature'], network: [] };
		const groups = rightsOf(extension({ granted: { permissions: before, devices: 'all' } }));
		expect(groups.map(({ rights }) => rights.map(({ fresh }) => fresh))).toEqual([
			[false, true],
			[false],
			[true, true]
		]);
		const placed = { ...permissions, place: true };
		const earlier = { permissions, devices: 'all' };
		expect(
			rightsOf(extension({ permissions: placed, granted: earlier }))[0]?.rights[2]
		).toMatchObject({ key: 'place', fresh: true, serious: true });
		const past = { ...permissions, history: true };
		expect(
			rightsOf(extension({ permissions: past, granted: earlier }))[0]?.rights[2]
		).toMatchObject({ key: 'history', fresh: true });
		// Une première installation n'a rien de nouveau à signaler.
		expect(
			rightsOf(extension()).flatMap(({ rights }) => rights.map(({ fresh }) => fresh))
		).not.toContain(true);
	});

	it('disent d’où viennent les appareils qu’elle apporte', () => {
		const bridge = { ...permissions, read: [], control: [], network: [], mqtt: ['z/#'] };
		const groups = rightsOf(
			extension({
				permissions: { ...bridge, matter: true, provide: true },
				granted: { permissions: bridge, devices: 'all' }
			})
		);
		expect(groups.map(({ rights }) => rights)).toEqual([
			[{ key: 'z/#', text: 'z/#', fresh: false, serious: true }],
			[
				{
					key: 'matter',
					text: 'tous les appareils Matter, serrures comprises',
					fresh: true,
					serious: true
				}
			],
			[{ key: 'provide', text: 'ses propres appareils', fresh: true, serious: false }]
		]);
	});

	it('disent quel compte en ligne elle utilise', () => {
		const none = { ...permissions, read: [], control: [], network: [] };
		const account = {
			service: 'Hilo',
			authorize: 'https://connexion.hiloenergie.com/a?b=c',
			redirect: 'https://my.home-assistant.io/redirect/oauth',
			api: ['https://api.hiloenergie.com'],
			stream: 'https://device.hiloenergie.com'
		};
		const asked = (granted: Permissions) =>
			rightsOf(
				extension({
					permissions: { ...none, account },
					granted: { permissions: granted, devices: 'all' }
				})
			)[0]?.rights;
		expect(asked({ ...none, account })).toEqual([
			{
				key: 'account',
				text: 'ton compte Hilo, relié sur connexion.hiloenergie.com',
				fresh: false,
				serious: true
			},
			{
				key: 'stream',
				text: 'une connexion ouverte avec device.hiloenergie.com et ses sous-domaines',
				fresh: false,
				serious: false
			}
		]);
		const other = { ...account, api: ['https://autre.example.com'] };
		expect(asked({ ...none, account: other })?.map(({ fresh }) => fresh)).toEqual([true, false]);
		expect(asked(none)?.map(({ fresh }) => fresh)).toEqual([true, true]);
	});

	it('disent où part ce qui est écrit pour relier un compte', () => {
		const none = { ...permissions, read: [], control: [], network: [] };
		const account = {
			service: 'Essai',
			api: ['https://api.example.com'],
			form: { fields: [], login: { url: 'https://compte.example.com/login' } }
		};
		const [asked] = rightsOf(extension({ permissions: { ...none, account }, granted: null }));
		expect(asked.rights.map(({ text }) => text)).toEqual([
			'ton compte Essai, relié sur compte.example.com'
		]);
		const scanned = {
			service: 'Essai',
			own: { fields: [] }
		};
		const [other] = rightsOf(
			extension({ permissions: { ...none, account: scanned }, granted: null })
		);
		expect(other.rights.map(({ text }) => text)).toEqual([
			'ton compte Essai, relié par l’extension elle-même'
		]);
		// Ses textes peuvent changer sans un nouvel accord.
		const before = { ...scanned, own: { fields: [], scan: 'Balaie' } };
		const granted = { permissions: { ...none, account: before }, devices: 'all' as const };
		const [same] = rightsOf(extension({ permissions: { ...none, account: scanned }, granted }));
		expect(same.rights[0].fresh).toBe(false);
	});

	it('disent une étoile en mots', () => {
		const network = ['https://a.example.com', 'https://*.example.com', 'tls://*.example.com:8883'];
		const none = { ...permissions, read: [], control: [], network };
		const [asked] = rightsOf(extension({ permissions: none, granted: null }));
		expect(asked.rights.map(({ text }) => text)).toEqual([
			'a.example.com',
			'tous les sites de example.com',
			'tous les sites de example.com:8883'
		]);
	});

	it('disent quel genre d’appareils elle joint dans la maison', () => {
		const none = { ...permissions, read: [], control: [], network: [] };
		const local = { service: '_googlecast._tcp', ports: [8009], identity: false };
		const asked = (granted: Permissions) =>
			rightsOf(
				extension({
					permissions: { ...none, local },
					granted: { permissions: granted, devices: 'all' }
				})
			)[0];
		expect(asked({ ...none, local })?.rights[0]).toMatchObject({
			text: 'les appareils « googlecast » que tu ajoutes, et eux seuls',
			fresh: false
		});
		expect(asked({ ...none, local: { ...local, ports: [80] } })?.rights[0]?.fresh).toBe(true);
		const samsung = { ...local, maker: 'Samsung', clear: [8001], wake: true };
		expect(asked({ ...none, local })?.rights).toHaveLength(1);
		const rights = rightsOf(
			extension({
				permissions: { ...none, local: samsung },
				granted: { permissions: { ...none, local }, devices: 'all' }
			})
		)[0]?.rights;
		expect(rights?.map(({ key, fresh }) => [key, fresh])).toEqual([
			['local', true],
			['clear', true],
			['wake', true]
		]);
		expect(rights?.[0]?.text).toContain('« googlecast Samsung »');
		const apple = { ...local, ports: [], model: 'AppleTV', announced: true };
		const own = rightsOf(extension({ permissions: { ...none, local: apple }, granted: null }))[0];
		expect(own?.rights.map(({ key }) => key)).toEqual(['local', 'announced']);
		expect(own?.rights[0]?.text).toContain('« googlecast AppleTV »');
		expect(leaks({ ...none, network: ['https://api.example.com'], local })).toBe(true);
	});

	it('préviennent qu’un moteur d’automatisations commande tout', () => {
		const none = { ...permissions, read: [], control: [], network: [] };
		const groups = rightsOf(extension({ permissions: { ...none, automation: true } }));
		expect(groups.map(({ title }) => title)).toEqual(['Exécuter']);
		expect(groups[0]?.rights[0]).toMatchObject({ key: 'automation', serious: true });
		expect(leaks({ ...none, network: ['https://api.example.com'], automation: true })).toBe(true);
	});

	it('préviennent qu’elle ouvre la maison à Internet', () => {
		const none = { ...permissions, read: [], control: [], network: [] };
		const groups = rightsOf(
			extension({
				permissions: { ...none, tunnel: true },
				granted: { permissions: none, devices: 'all' }
			})
		);
		expect(groups.map(({ title }) => title)).toEqual(['Ouvrir à Internet']);
		expect(groups[0]?.rights[0]).toMatchObject({ key: 'tunnel', fresh: true, serious: true });
	});

	it('nomment les appareils Bluetooth, et redemandent un accord pour d’autres fabricants', () => {
		const none = { ...permissions, read: [], control: [], network: [] };
		const bluetooth = { makers: [171] };
		const asks = (known: object) =>
			rightsOf(
				extension({
					permissions: { ...none, bluetooth },
					granted: { permissions: { ...none, ...known }, devices: 'all' }
				})
			)[0]?.rights[0];
		expect(asks({})).toMatchObject({ key: 'bluetooth', fresh: true });
		expect(asks({ bluetooth: { makers: [76] } })?.fresh).toBe(true);
		expect(asks({ bluetooth })?.fresh).toBe(false);
		expect(leaks({ ...none, bluetooth, network: ['https://a.example.com'] })).toBe(true);
	});

	it('disent où les caméras rencontrent un navigateur', () => {
		const none = { ...permissions, read: [], control: [], network: [] };
		const live = ['https://camera.example.com'];
		const asks = (known: object) =>
			rightsOf(
				extension({
					permissions: { ...none, live },
					granted: { permissions: { ...none, ...known }, devices: 'all' }
				})
			)[0];
		expect(asks({})?.title).toBe('Montrer en direct');
		expect(asks({})?.rights[0]).toMatchObject({ key: 'live', fresh: true });
		expect(asks({})?.rights[0]?.text).toContain('camera.example.com');
		expect(asks({ live })?.rights[0]?.fresh).toBe(false);
	});

	it('préviennent quand une valeur peut sortir de la maison', () => {
		expect(leaks(permissions)).toBe(true);
		expect(leaks({ ...permissions, network: [] })).toBe(false);
		expect(leaks({ ...permissions, read: [] })).toBe(false);
		expect(leaks({ ...permissions, read: [], place: true })).toBe(true);
		expect(leaks({ ...permissions, read: [], mqtt: ['z/#'] })).toBe(true);
		expect(leaks({ ...permissions, read: [], matter: true })).toBe(true);
		expect(leaks({ ...permissions, read: [], esphome: true })).toBe(true);
	});

	it('ne concernent que certains appareils', () => {
		const device = (id: string, capability: Capability): Device => ({
			id,
			name: id,
			placement: null,
			capabilities: [capability]
		});
		const devices = [device('a', 'lock'), device('b', 'power'), device('c', 'temperature')];
		expect(concerned(permissions, devices).map(({ id }) => id)).toEqual(['a', 'c']);
	});
});

describe('état d’une extension', () => {
	it('tient en une phrase', () => {
		expect(stateOf(extension())).toBe('Attend ton accord');
		expect(stateOf(extension({ granted: { permissions, devices: 'all' } }))).toMatch(
			/nouvelles permissions/
		);
		expect(stateOf(extension({ status: 'outdated' }))).toMatch(/ne convient plus/);
		const fallen = { status: 'fallen', reason: 'elle n’a pas répondu à temps', retry_s: 128 };
		expect(stateOf(extension(fallen))).toBe(
			'En panne : elle n’a pas répondu à temps. Nouvel essai après 2\u00a0min.'
		);
	});
});
