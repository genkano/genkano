/** Temps laissé à l'appareil avant de revenir à la valeur qu'il rapporte. */
const SETTLE = 1000;

interface Options {
	/** La valeur rapportée par l'appareil. */
	reported: () => number;
	/** Une commande attend la réponse de l'appareil. */
	busy: () => boolean;
	send: (value: number) => void;
	/**
	 * `live` envoie pendant le geste, pour voir la lumière changer.
	 * `end` attend la fin du geste, pour un moteur ou un chauffage.
	 */
	mode: 'live' | 'end';
}

/**
 * Un réglage en cours : il montre la valeur voulue tant que l'appareil ne l'a
 * pas confirmée, puis celle que l'appareil rapporte.
 *
 * À créer pendant l'initialisation d'un composant.
 */
export class Setting {
	#wanted = $state<number>();
	/** Un envoi est prévu. */
	#waiting = $state(false);
	#timer: ReturnType<typeof setTimeout> | undefined;
	#options: Options;

	constructor(options: Options) {
		this.#options = options;
		$effect(() => {
			if (this.#wanted === undefined || this.#waiting || options.busy()) return;
			const settle = setTimeout(() => (this.#wanted = undefined), SETTLE);
			return () => clearTimeout(settle);
		});
		// Un geste fini juste avant de quitter l'écran part quand même.
		$effect(() => () => this.#flush());
	}

	get value(): number {
		return this.#wanted ?? this.#options.reported();
	}

	set(value: number) {
		this.#wanted = value;
		if (this.#options.mode === 'end') clearTimeout(this.#timer);
		else if (this.#waiting) return;
		this.#waiting = true;
		this.#timer = setTimeout(() => this.#flush(), this.#options.mode === 'end' ? 500 : 150);
	}

	#flush() {
		clearTimeout(this.#timer);
		if (!this.#waiting) return;
		this.#waiting = false;
		if (this.#wanted !== undefined) this.#options.send(this.#wanted);
	}
}
