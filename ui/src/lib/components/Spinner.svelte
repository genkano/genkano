<!-- Un travail en cours. Le texte voisin le dit, ce rond le montre seulement. -->
<span class="spinner" aria-hidden="true"></span>

<style>
	.spinner {
		display: inline-block;
		flex: none;
		width: 1.125em;
		height: 1.125em;
		border: var(--line) solid color-mix(in srgb, currentColor 28%, transparent);
		border-top-color: currentColor;
		border-radius: var(--round);
		vertical-align: -0.2em;
		animation: turn var(--turning) linear infinite;
	}

	@keyframes turn {
		to {
			rotate: 1turn;
		}
	}

	/* Sans mouvement, il respire au lieu de tourner. */
	@media (prefers-reduced-motion: reduce) {
		.spinner {
			animation: waiting var(--waiting) var(--ease) infinite alternate;
		}
	}
</style>
