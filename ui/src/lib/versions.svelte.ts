import { createContext } from 'svelte';
import { read } from './api';
import type { Installed, Offer } from './model';

/** Le serveur cherche une fois par jour : le demander plus souvent n'apprend rien. */
const REFRESH = 60 * 60 * 1000;

/** La version de Rusty Home et celle qui l'attend, pour un administrateur. */
export class Versions {
	known = $state.raw<Installed>();

	/** Ce que propose le magasin d'extensions, ou `null` avant sa première lecture. */
	offers = $state.raw<Offer[] | null>(null);
	/** Les extensions qui ont une nouvelle version. */
	readonly updates = $derived((this.offers ?? []).filter(({ newer }) => newer));

	/** `now` fait relire le magasin au serveur, au lieu de sa dernière lecture. */
	async loadOffers(now = false) {
		this.offers = await read<Offer[] | null>(now ? 'store/published' : 'store');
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
