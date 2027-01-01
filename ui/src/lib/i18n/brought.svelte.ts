import { language } from './index';
import { table } from './table';

/** Les textes que les extensions installées apportent dans la langue de cet écran. */
class Brought {
	/** Remplacés d'un coup : ce qui est déjà à l'écran se traduit alors. */
	phrases = $state.raw(table({}));
	#known = 0;

	/** Relit les textes après un changement annoncé par le serveur. */
	async follow(revision: number, read: (path: string) => Promise<Record<string, string>>) {
		if (revision === this.#known) return;
		this.#known = revision;
		try {
			const phrases = await read(`phrases/${language}`);
			if (revision === this.#known) this.phrases = table(phrases);
		} catch {
			// Les textes restent dans la langue de l'extension jusqu'à la prochaine annonce.
			if (revision === this.#known) this.#known = 0;
		}
	}

	/** Le serveur a peut-être redémarré : son compte recommence. */
	forget() {
		this.#known = 0;
	}
}

export const brought = new Brought();
