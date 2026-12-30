import { untilNextMinute } from './wall';

/** L'heure, mise à jour au début de chaque minute. À créer pendant l'initialisation d'un composant. */
export class Clock {
	now = $state(Date.now());

	constructor() {
		$effect(() => {
			let timer: ReturnType<typeof setTimeout> | undefined;
			const tick = () => {
				clearTimeout(timer);
				this.now = Date.now();
				timer = setTimeout(tick, untilNextMinute(this.now));
			};
			tick();
			// Un appareil qui se réveille montre tout de suite la bonne heure.
			document.addEventListener('visibilitychange', tick);
			return () => {
				clearTimeout(timer);
				document.removeEventListener('visibilitychange', tick);
			};
		});
	}
}
