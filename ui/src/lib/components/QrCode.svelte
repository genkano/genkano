<script lang="ts">
	import type { Squares } from '#lib/model.ts';

	interface Props {
		code: Squares;
		label: string;
	}

	let { code, label }: Props = $props();

	/** L'espace blanc autour du code, sans lequel un téléphone ne le lit pas. */
	const QUIET = 4;
	const side = $derived(code.size + 2 * QUIET);
</script>

<svg viewBox="{-QUIET} {-QUIET} {side} {side}" role="img" aria-label={label}>
	<path d={code.path} />
</svg>

<style>
	svg {
		width: 100%;
		max-width: 15rem;
		border-radius: var(--radius);
		/* Toujours sombre sur clair : certaines applications ne lisent pas l'inverse. */
		background: var(--lamp-white);
		fill: var(--on-light);
		shape-rendering: crispEdges;
	}
</style>
