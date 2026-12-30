<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { isOn, type LiveHome } from '#lib/live.ts';
	import type { Device } from '#lib/model.ts';
	import { controlIcon, valuesOf } from '#lib/room.ts';
	import LightButton from './LightButton.svelte';

	interface Props {
		devices: Device[];
		live: LiveHome;
		/** Les commandes peuvent partir. */
		ready: boolean;
		onpower: (device: Device, on: boolean) => void;
	}

	let { devices, live, ready, onpower }: Props = $props();

	const rows = $derived(
		devices.map((device) => ({
			device,
			on: isOn(live, device.id),
			available: !live.unavailable.includes(device.id),
			busy: Object.values(live.pending).includes(device.id),
			values: valuesOf(live, device)
		}))
	);
</script>

<ul>
	{#each rows as { device, on, available, busy, values } (device.id)}
		<li>
			<div>
				<strong>{device.name}</strong>
				<p>{values}</p>
			</div>
			{#if device.capabilities.includes('power')}
				<LightButton
					label={t('Allumer, {name}', { name: device.name })}
					icon={controlIcon(device) ?? 'plug'}
					{on}
					{busy}
					disabled={!ready || !available}
					onchange={(next) => onpower(device, next)}
				/>
			{/if}
		</li>
	{/each}
</ul>

<style>
	ul {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 20rem), 1fr));
		gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	div {
		min-width: 0;
		overflow-wrap: anywhere;
	}

	p {
		font-size: var(--text-s);
	}
</style>
