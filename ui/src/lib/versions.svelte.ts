import { createContext } from 'svelte';
import { read } from './api';
import type { Installed } from './model';

/** Le serveur cherche une fois par jour : le demander plus souvent n'apprend rien. */
const REFRESH = 60 * 60 * 1000;

/** La version de Rusty Home et celle qui l'attend, pour un administrateur. */
export class Versions {
	known = $state.raw<Installed>();

	async load(): Promise<Installed> {
		this.known = await read<Installed>('updates');
		return this.known;
	}

	/** Se tient au courant jusqu'à l'appel de la fonction rendue. */
	follow(): () => void {
		const look = () => void this.load().catch(() => {});
		look();
		const timer = setInterval(look, REFRESH);
		return () => clearInterval(timer);
	}
}

export const [getVersions, setVersions] = createContext<Versions>();
