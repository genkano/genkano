<script module lang="ts">
	const PATHS = {
		lamp: 'M8 4h8l3 9H5zM12 13v7M8 20h8',
		plug: 'M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3',
		cover: 'M4 4h16v16H4zM4 9h16M4 14h16',
		heating: 'M5 6v12M10 6v12M14 6v12M19 6v12M3 9h18M3 15h18',
		lock: 'M6 11h12v9H6zM8.5 11V7.5a3.5 3.5 0 0 1 7 0V11',
		camera: 'M3.5 7h11v10h-11zM14.5 11l6-3v8l-6-3',
		media: 'M4 5h16v11H4zM9 20h6M10.5 8.5v4l3.5-2z',
		vacuum: 'M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM4.5 9.5h15M12 13a2 2 0 1 0 0 4 2 2 0 0 0 0-4z',
		scene: 'M12 3v4M12 17v4M3 12h4M17 12h4M6 6l2.5 2.5M15.5 15.5L18 18M18 6l-2.5 2.5M8.5 15.5L6 18',
		back: 'M15 5l-7 7 7 7',
		up: 'M12 19V5M6 11l6-6 6 6',
		close: 'M6 6l12 12M18 6L6 18',
		down: 'M6 9.5l6 6 6-6',
		check: 'M5 12.5l4.5 4.5L19 7.5',
		plus: 'M12 5v14M5 12h14',
		home: 'M4 11l8-7 8 7v9h-5.5v-5.5h-5V20H4z',
		automation: 'M13 3L5 13.5h6L10 21l9-11h-6.5z',
		device: 'M5 5h14v10H5zM9 19h6M12 15v4',
		extension: 'M5 5h5.5v5.5H5zM13.5 5H19v5.5h-5.5zM5 13.5h5.5V19H5zM16.25 13.5V19M13.5 16.25H19',
		energy: 'M4 20h16M7 16.5v-5M12 16.5V4.5M17 16.5v-8',
		history: 'M4 4v16h16M7.5 15l3.5-5 3.5 3L19 7',
		backup: 'M4 5h16v4.5H4zM5.5 9.5V19h13V9.5M9.5 13h5',
		update: 'M12 4v11M7 10.5l5 5 5-5M5 20h14',
		log: 'M5 4h14v16H5zM8.5 8.5h7M8.5 12h7M8.5 15.5h4',
		draw: 'M4 20l1-4.5L16 4.5l3.5 3.5L8.5 19zM13.5 7l3.5 3.5',
		people:
			'M9 11.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM3 20a6 6 0 0 1 12 0M16 5a3.5 3.5 0 0 1 0 6.5M18 14.8a6 6 0 0 1 3 5.2',
		remote:
			'M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM4 12h16M12 4c2.5 2.3 3.5 5 3.5 8s-1 5.7-3.5 8c-2.5-2.3-3.5-5-3.5-8s1-5.7 3.5-8z',
		look: 'M12 4a8 8 0 1 0 0 16zM12 4a8 8 0 0 1 0 16',
		board: 'M4 5h7v14H4zM14 5h6v5.5h-6zM14 13.5h6V19h-6z',
		more: 'M5 12h.01M12 12h.01M19 12h.01'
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
		stroke-width: 1.9;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
</style>
