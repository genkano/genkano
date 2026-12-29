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

	/** Change seulement avec la demande, pas à chaque valeur reçue. */
	address = $derived.by(() => this.#addressOf(this.#wanted()));

	constructor(wanted: () => Wanted, addressOf: (wanted: Wanted) => string) {
		this.#wanted = wanted;
		this.#addressOf = addressOf;
		$effect(() => {
			const address = this.address;
			let current = true;
			const load = async () => {
				try {
					const answer = await read<Answer>(address);
					if (!current) return;
					this.loaded = { wanted: this.#wanted(), address, answer };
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
