<script lang="ts">
	import type { Connection } from '#lib/connection.svelte.ts';
	import type { Device } from '#lib/model.ts';
	import DeviceTile from './DeviceTile.svelte';

	let { devices, connection }: { devices: Device[]; connection: Connection } = $props();
</script>

<ul>
	{#each devices as device (device.id)}<DeviceTile {device} {connection} />{/each}
</ul>

<style>
	ul {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 17rem), 1fr));
		gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}
</style>
