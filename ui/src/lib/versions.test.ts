import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { read, request } from './api';
import type { LogLine, Offer } from './model';
import { Versions } from './versions.svelte';

vi.mock('./api', () => ({ read: vi.fn(), request: vi.fn() }));

const offer = (id: string, newer = true) => ({ id, newer, installed: '0.1.0' }) as Offer;

describe('installer depuis le magasin', () => {
	let versions: Versions;
	beforeEach(() => {
		versions = new Versions();
		versions.offers = [offer('a'), offer('b'), offer('c')];
		vi.mocked(read).mockImplementation(async (path) =>
			path.startsWith('logs') ? [] : [offer('a', false), offer('b'), offer('c', false)]
		);
	});
	afterEach(() => vi.resetAllMocks());

	it('va une par une, et un échec n’arrête pas les suivantes', async () => {
		const seen: unknown[] = [];
		vi.mocked(request).mockImplementation(async (_, path) => {
			seen.push([path, versions.installing, versions.updates.map(({ id }) => id)]);
			return path === 'store/b' ? 'Refusée.' : null;
		});
		await versions.install(['a', 'b', 'c']);
		expect(seen).toEqual([
			['store/a', 'a', ['a', 'b', 'c']],
			['store/b', 'b', ['b', 'c']],
			['store/c', 'c', ['b', 'c']]
		]);
		expect(versions.problems).toEqual({ b: 'Refusée.' });
		expect(versions.work).toBeUndefined();
		expect(versions.updates.map(({ id }) => id)).toEqual(['b']);
	});

	it('ne lance pas deux travaux à la fois', async () => {
		let finish = (_: null) => {};
		vi.mocked(request).mockReturnValue(new Promise((done) => (finish = done)));
		const first = versions.install(['a', 'b']);
		expect(versions.stageOf('a')).toBe('running');
		expect(versions.stageOf('b')).toBe('waiting');
		await versions.install(['c']);
		await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
		finish(null);
		await first;
		expect(versions.stageOf('a')).toBeUndefined();
	});

	it('raconte ce que font ces extensions, et rien d’avant', async () => {
		const line = (at_ms: number, extension: string | null, text: string): LogLine => ({
			at_ms,
			level: 'info',
			extension,
			text
		});
		const log = [line(5, 'a', 'avant')];
		vi.mocked(read).mockImplementation(async (path) => {
			if (!path.startsWith('logs')) return [];
			const since = Number(path.split('=')[1] ?? 0);
			return log.filter(({ at_ms }) => at_ms >= since);
		});
		vi.mocked(request).mockImplementation(async () => {
			log.push(line(6, 'a', 'téléchargement'), line(7, null, 'autre'), line(8, 'z', 'autre'));
			return null;
		});
		await versions.install(['a']);
		expect(versions.story.map(({ text }) => text)).toEqual(['téléchargement']);
	});

	it('se termine même si le magasin ne répond plus', async () => {
		vi.mocked(request).mockResolvedValue(null);
		vi.mocked(read).mockRejectedValue(new Error('hors ligne'));
		await versions.install(['a']);
		expect(versions.work).toBeUndefined();
		// La dernière lecture ne sait pas encore que « a » est à jour.
		expect(versions.updates.map(({ id }) => id)).toEqual(['b', 'c']);
	});
});
