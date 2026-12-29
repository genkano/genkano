<script module lang="ts">
	const PATHS = {
		lamp: 'M8 4h8l3 9H5zM12 13v7M8 20h8',
		plug: 'M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3',
		cover: 'M4 4h16v16H4zM4 9h16M4 14h16',
		heating: 'M5 6v12M10 6v12M14 6v12M19 6v12M3 9h18M3 15h18',
		lock: 'M6 11h12v9H6zM8.5 11V7.5a3.5 3.5 0 0 1 7 0V11',
		scene: 'M12 3v4M12 17v4M3 12h4M17 12h4M6 6l2.5 2.5M15.5 15.5L18 18M18 6l-2.5 2.5M8.5 15.5L6 18',
		back: 'M15 5l-7 7 7 7',
		up: 'M12 19V5M6 11l6-6 6 6',
		close: 'M6 6l12 12M18 6L6 18'
	};
	export type IconName = keyof typeof PATHS;
</script>

<script lang="ts">
	let { name }: { name: IconName } = $props();
</script>

<svg viewBox="0 0 24 24" aria-hidden="true"><path d={PATHS[name]} /></svg>

<style>
	svg {
		width: 1.375rem;
		height: 1.375rem;
		fill: none;
		stroke: currentColor;
		stroke-width: 2.2;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
</style>
