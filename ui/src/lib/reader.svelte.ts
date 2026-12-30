import { read } from './api';
import type { Curve, MeasureCapability, Period } from './model';

/** Le serveur écrit une mesure toutes les cinq minutes. */
export const REFRESH = 5 * 60 * 1000;

/** Lit ce qui est voulu et le garde à jour, tant que le composant qui le crée est affiché. */
export class Reader<Wanted, Answer> {
	/** La dernière réponse reste affichée pendant le chargement de la suivante. */
	loaded = $state.raw<{ wanted: Wanted; address: string; answer: Answer }>();
	failed = $state(false);

	#wanted: () => Wanted;
	#addressOf: (wanted: Wanted) => string;
	#again: ((wanted: Wanted, answer: Answer) => string) | undefined;

	/** Change seulement avec la demande, pas à chaque valeur reçue. */
	address = $derived.by(() => this.#addressOf(this.#wanted()));

	/** `again` donne l'adresse d'une relecture, si elle dépend de la réponse d'avant. */
	constructor(
		wanted: () => Wanted,
		addressOf: (wanted: Wanted) => string,
		again?: (wanted: Wanted, answer: Answer) => string
	) {
		this.#wanted = wanted;
		this.#addressOf = addressOf;
		this.#again = again;
		$effect(() => {
			const address = this.address;
			let current = true;
			let next = address;
			const load = async () => {
				try {
					const answer = await read<Answer>(next);
					if (!current) return;
					const wanted = this.#wanted();
					this.loaded = { wanted, address, answer };
					next = this.#again?.(wanted, answer) ?? address;
					this.failed = false;
				} catch {
					if (current) this.failed = true;
				}
			};
			void load();
			const timer = setInterval(load, REFRESH);
			return () => {
				current = false;
				clearInterval(timer);
			};
		});
	}
}

export interface WantedCurve {
	measure: { device: string; capability: MeasureCapability; label: string };
	period: Period;
}

export class CurveReader extends Reader<WantedCurve, Curve> {
	constructor(wanted: () => WantedCurve) {
		super(wanted, ({ measure: { device, capability }, period }) => {
			return `history?${new URLSearchParams({ device, capability, period })}`;
		});
	}
}
