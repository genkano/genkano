import { createContext } from 'svelte';
import { read, request } from './api';
import type { Installed, Offer } from './model';

/** Le serveur cherche une fois par jour : le demander plus souvent n'apprend rien. */
const REFRESH = 60 * 60 * 1000;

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
		for (const [at, id] of ids.entries()) {
			this.work = { ids, at };
			const problem = await request('POST', `store/${id}`);
			if (problem) this.problems = { ...this.problems, [id]: problem };
			else this.#done = [...this.#done, id];
		}
		// Le magasin se relit à la fin : les fiches ne changent pas de place pendant le travail.
		try {
			await this.loadOffers();
			this.#done = [];
		} catch {
			// La prochaine lecture comparera de nouveau.
		}
		this.work = undefined;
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
