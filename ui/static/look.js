// L'apparence connue de cet écran, avant la réponse du serveur (voir theme.ts).
try {
	const { style, corners } = JSON.parse(localStorage.getItem('look') ?? '{}');
	const root = document.documentElement;
	if (style) root.setAttribute('style', style);
	if (corners) root.dataset.corners = corners;
	root.dataset.scheme = localStorage.getItem('scheme') ?? 'auto';
} catch {
	// Sans stockage, l'écran garde le thème d'origine jusqu'à la réponse.
}
