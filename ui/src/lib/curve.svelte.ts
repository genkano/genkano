import { read } from './api';
import type { Curve, MeasureCapability, Period } from './model';

/** Le serveur écrit une mesure toutes les cinq minutes. */
const REFRESH = 5 * 60 * 1000;

export interface WantedCurve {
	measure: { device: string; capability: MeasureCapability; label: string };
	period: Period;
}

/** Lit la courbe voulue et la garde à jour, tant que le composant qui la crée est affiché. */
export class CurveReader {
	/** La dernière courbe reçue reste affichée pendant le chargement de la suivante. */
	loaded = $state.raw<WantedCurve & { address: string; curve: Curve }>();
	failed = $state(false);

	#wanted: () => WantedCurve;

	/** Change seulement avec la courbe demandée, pas à chaque valeur reçue. */
	address = $derived.by(() => {
		const { measure, period } = this.#wanted();
		const { device, capability } = measure;
		return `history?${new URLSearchParams({ device, capability, period })}`;
	});

	constructor(wanted: () => WantedCurve) {
		this.#wanted = wanted;
		$effect(() => {
			const address = this.address;
			let current = true;
			const load = async () => {
				try {
					const curve = await read<Curve>(address);
					if (!current) return;
					this.loaded = { ...this.#wanted(), address, curve };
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
