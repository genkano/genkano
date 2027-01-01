import { createContext } from 'svelte';
import { read, request } from './api';
import { continued, lastMoment } from './logs';
import type { Installed, LogLine, Offer } from './model';

/** Le serveur cherche une fois par jour : le demander plus souvent n'apprend rien. */
const REFRESH = 60 * 60 * 1000;
/** Entre deux lectures du journal pendant une installation. */
const PACE = 1000;

/** La version de Genkano et celle qui l'attend, pour un administrateur. */
export class Versions {
	known = $state.raw<Installed>();

	/** Ce que propose le magasin d'extensions, ou `null` avant sa première lecture. */
	offers = $state.raw<Offer[] | null>(null);
	/** Les extensions qui ont une nouvelle version. */
	readonly updates = $derived(
		(this.offers ?? []).filter(({ id, newer }) => newer && !this.#done.includes(id))
	);

	/** Les installations en cours, une par une. `at` est le rang de celle qui avance. */
	work = $state.raw<{ ids: string[]; at: number }>();
	/** L'extension qui s'installe maintenant. */
	readonly installing = $derived(this.work?.ids[this.work.at]);
	/** Pourquoi la dernière installation de chacune a échoué. */
	problems = $state.raw<Record<string, string>>({});
	/** Ce que Genkano raconte du dernier travail, gardé jusqu'au suivant. */
	story = $state.raw<LogLine[]>([]);
	/** Celles déjà installées depuis la dernière lecture du magasin. */
	#done = $state.raw<string[]>([]);

	/** `now` fait relire le magasin au serveur, au lieu de sa dernière lecture. */
	async loadOffers(now = false) {
		this.offers = await read<Offer[] | null>(now ? 'store/published' : 'store');
		// Pendant un travail, cette lecture a pu partir avant la dernière installation.
		if (!this.work) this.#done = [];
	}

	/** Installe ou met à jour ces extensions. Celle qui échoue n'arrête pas les suivantes. */
	async install(ids: string[]) {
		if (this.work || ids.length === 0) return;
		this.problems = {};
		this.story = [];
		this.work = { ids, at: 0 };
		const stop = await this.#listen(ids);
		for (const [at, id] of ids.entries()) {
			this.work = { ids, at };
			const problem = await request('POST', `store/${id}`);
			if (problem) this.problems = { ...this.problems, [id]: problem };
			else this.#done = [...this.#done, id];
		}
		await stop();
		// Le magasin se relit à la fin : les fiches ne changent pas de place pendant le travail.
		try {
			await this.loadOffers();
			this.#done = [];
		} catch {
			// La prochaine lecture comparera de nouveau.
		}
		this.work = undefined;
	}

	/**
	 * Suit ce que ces extensions écrivent dans le journal, jusqu'à l'appel de la
	 * fonction rendue. Sans journal, le travail se fait quand même.
	 */
	async #listen(ids: string[]): Promise<() => Promise<void>> {
		let since: number;
		try {
			// L'heure du serveur, pas celle de cet écran.
			since = lastMoment(await read<LogLine[]>('logs')) + 1;
		} catch {
			return async () => {};
		}
		let known: LogLine[] = [];
		let busy: Promise<void> | undefined;
		const look = async () => {
			try {
				const from = known.length > 0 ? lastMoment(known) : since;
				known = continued(known, from, await read<LogLine[]>(`logs?since=${from}`));
				this.story = known.filter(({ extension }) => extension && ids.includes(extension));
			} catch {
				// La prochaine lecture reprendra au même endroit.
			}
		};
		const timer = setInterval(() => {
			busy ??= look().finally(() => (busy = undefined));
		}, PACE);
		return async () => {
			clearInterval(timer);
			await busy;
			await look();
		};
	}

	/** Le dernier message de cette extension pendant son installation. */
	lastWord(id: string): string | undefined {
		if (this.installing !== id) return undefined;
		const text = this.story.findLast(({ extension }) => extension === id)?.text;
		// Seul sur sa ligne, il commence comme une phrase.
		return text && text.charAt(0).toUpperCase() + text.slice(1);
	}

	/** Où en est cette extension dans le travail en cours. */
	stageOf(id: string): 'waiting' | 'running' | 'done' | undefined {
		if (this.#done.includes(id)) return 'done';
		const rank = this.work?.ids.indexOf(id) ?? -1;
		if (!this.work || rank < this.work.at) return undefined;
		return rank === this.work.at ? 'running' : 'waiting';
	}

	async load(): Promise<Installed> {
		this.known = await read<Installed>('updates');
		return this.known;
	}

	/** Se tient au courant jusqu'à l'appel de la fonction rendue. */
	follow(): () => void {
		const look = () => {
			void this.load().catch(() => {});
			void this.loadOffers().catch(() => {});
		};
		look();
		const timer = setInterval(look, REFRESH);
		return () => clearInterval(timer);
	}
}

export const [getVersions, setVersions] = createContext<Versions>();
