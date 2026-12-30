import { createContext } from 'svelte';
import { remember } from './theme';
import { DEFAULT, parseWall, type WallSettings } from './wall';

/** Le mode mural de cet écran : son réglage, son repos et ce qui le garde allumé. */
export class Wall {
	settings = $state.raw<WallSettings>(DEFAULT);
	/** Personne ne touche l'écran : il ne montre plus que l'heure. */
	resting = $state(false);
	/** `refused` si le navigateur ne laisse pas la page garder l'écran allumé. */
	light = $state<'kept' | 'refused'>();

	/** Lit le réglage gardé par cet écran, une fois la page dans le navigateur. */
	load() {
		let known: string | null = null;
		try {
			known = localStorage.getItem('wall');
		} catch {
			// Sans stockage, l'écran n'est pas une tablette murale.
		}
		this.#show(parseWall(known));
	}

	change(part: Partial<WallSettings>) {
		const settings = { ...this.settings, ...part };
		remember('wall', JSON.stringify(settings));
		this.#show(settings);
	}

	#show(settings: WallSettings) {
		this.settings = settings;
		document.documentElement.toggleAttribute('data-wall', settings.on);
	}

	/** Garde l'écran allumé jusqu'à l'appel de la fonction rendue. */
	keepAwake(): () => void {
		let lock: WakeLockSentinel | undefined;
		let done = false;
		const ask = async () => {
			// Le navigateur éteint la demande dès que la page est cachée.
			if (done || document.visibilityState !== 'visible' || (lock && !lock.released)) return;
			try {
				// Absent quand la connexion n'est pas chiffrée.
				if (!('wakeLock' in navigator)) throw new Error('wakeLock');
				lock = await navigator.wakeLock.request('screen');
				if (done) void lock.release();
				else this.light = 'kept';
			} catch {
				this.light = 'refused';
			}
		};
		void ask();
		document.addEventListener('visibilitychange', ask);
		// Une batterie faible peut aussi l'avoir éteinte.
		const again = setInterval(ask, 60_000);
		return () => {
			done = true;
			clearInterval(again);
			document.removeEventListener('visibilitychange', ask);
			void lock?.release();
			this.light = undefined;
		};
	}
}

export const [getWall, setWall] = createContext<Wall>();
