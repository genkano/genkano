import { parseLengths, type Lengths } from './length';
import { remember } from './theme';

let known: string | null = null;
try {
	known = localStorage.getItem('lengths');
} catch {
	// Sans stockage, l'écran compte en mètres.
}
let chosen = $state<Lengths>(parseLengths(known));

/** Les mesures de cet écran, comme sa langue : chacun lit le plan dans les siennes. */
export const measure = {
	get lengths() {
		return chosen;
	},
	set lengths(next: Lengths) {
		chosen = next;
		remember('lengths', next);
	}
};
