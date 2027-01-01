/** Des phrases et leur traduction, prêtes à être cherchées. */
export interface Table {
	phrases: Record<string, string>;
	/** Les phrases à trous, la plus précise d'abord. */
	patterns: { pattern: RegExp; translated: string; weight: number }[];
}

export function table(phrases: Record<string, string>): Table {
	const patterns = Object.entries(phrases)
		.filter(([written]) => written.includes('{'))
		.map(([written, translated]) => ({
			pattern: new RegExp(
				`^${written.replace(/[.*+?^$()|[\]\\]/g, '\\$&').replace(/\{(\w+)\}/g, '(?<$1>.+)')}$`,
				's'
			),
			translated,
			weight: written.replace(/\{\w+\}/g, '').length
		}))
		.sort((one, other) => other.weight - one.weight);
	return { phrases, patterns };
}

/** Cherche dans chaque table, l'une après l'autre. Un trou peut contenir une autre phrase. */
export function translate(text: string, tables: Table[]): string {
	for (const { phrases, patterns } of tables) {
		if (Object.hasOwn(phrases, text)) return phrases[text];
		for (const { pattern, translated } of patterns) {
			const parts = pattern.exec(text)?.groups;
			if (parts) {
				return translated.replace(/\{(\w+)\}/g, (_, name) => translate(parts[name], tables));
			}
		}
	}
	return text;
}
