import type { State } from './model';

const decimal = new Intl.NumberFormat('fr', {
	minimumFractionDigits: 1,
	maximumFractionDigits: 1
});

/** Une valeur en quelques mots, par exemple « 21,4 °C ». */
export function describe(state: State): string {
	switch (state.capability) {
		case 'power':
			return state.value ? 'Allumé' : 'Éteint';
		case 'lock':
			return state.value ? 'Verrouillé' : 'Déverrouillé';
		case 'occupancy':
			return state.value ? 'Présence' : 'Personne';
		case 'contact':
			return state.value ? 'Ouvert' : 'Fermé';
		case 'brightness':
			return `Luminosité ${state.value} %`;
		case 'color_temperature':
			return `Blanc ${Math.round(1_000_000 / state.value / 100) * 100} K`;
		case 'cover_position':
			return `Ouvert à ${state.value} %`;
		case 'target_temperature':
			return `Consigne ${decimal.format(state.value / 10)} °C`;
		case 'temperature':
			return `${decimal.format(state.value / 10)} °C`;
		case 'humidity':
			return `Humidité ${state.value} %`;
		case 'consumption':
			return `${state.value} W`;
		case 'battery':
			return `Pile ${state.value} %`;
	}
}
