import { LOCALE } from './i18n';
import { said } from './i18n/phrases';
import type { Offer } from './model';

/** Ce que la personne veut voir du magasin. */
export type Shelf = 'all' | 'new' | 'installed';

/** Une extension livrée se lit dans la langue de l'écran, une autre comme son auteur l'écrit. */
export const offerText = (offer: Offer, written: string) =>
	offer.shipped ? said(written) : written;

const installable = ({ installed, shipped }: Offer) => installed === null && !shipped;

/** Les offres d'un rayon. Une extension livrée pour un réseau absent n'est que dans « Toutes ». */
export function onShelf(offers: Offer[], shelf: Shelf): Offer[] {
	if (shelf === 'new') return offers.filter(installable);
	if (shelf === 'installed') return offers.filter(({ installed }) => installed !== null);
	return offers;
}

/** Sans accent ni majuscule : « télé » et « Tele » sont le même mot. */
const plain = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

/** Les mots cherchés. Un pluriel trouve aussi le singulier. */
const wordsOf = (query: string) =>
	(plain(query).match(/[\p{L}\p{N}]+/gu) ?? []).map((word) =>
		word.length > 3 ? word.replace(/[sx]$/, '') : word
	);

/** Ce qui reste à faire passe devant. */
const rank = (offer: Offer) => (offer.newer ? 0 : installable(offer) ? 1 : 2);

/**
 * Les offres qui contiennent tous les mots, dans leur nom ou leur description.
 * Celles qui les ont dans leur nom passent devant.
 */
export function find(offers: Offer[], query: string): Offer[] {
	const words = wordsOf(query);
	const holds = (text: string) => words.every((word) => text.includes(word));
	return offers
		.map((offer) => {
			const name = offerText(offer, offer.name);
			// Le nom d'origine compte aussi : il est dans la documentation et sur GitHub.
			const names = plain(`${name} ${offer.name} ${offer.id}`);
			const all = `${names} ${plain(offerText(offer, offer.description))}`;
			return { offer, name, named: holds(names), found: holds(all) };
		})
		.filter(({ found }) => found)
		.sort(
			(a, b) =>
				Number(b.named) - Number(a.named) ||
				rank(a.offer) - rank(b.offer) ||
				a.name.localeCompare(b.name, LOCALE)
		)
		.map(({ offer }) => offer);
}
