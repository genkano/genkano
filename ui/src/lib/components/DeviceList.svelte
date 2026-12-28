<script lang="ts">
	import { describe } from '#lib/format.ts';
	import { isOn, type LiveHome } from '#lib/live.ts';
	import type { Device } from '#lib/model.ts';
	import Button from './Button.svelte';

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
			values: (live.states[device.id] ?? [])
				.filter((state) => state.capability !== 'power')
				.map(describe)
				.join(', ')
		}))
	);
</script>

<ul>
	{#each rows as { device, on, available, busy, values } (device.id)}
		<li>
			<div>
				<strong>{device.name}</strong>
				<p>
					{available
						? values || (live.states[device.id] ? '' : 'Aucune valeur reçue')
						: 'Injoignable'}
				</p>
			</div>
			{#if device.capabilities.includes('power')}
				<Button
					variant={on ? 'filled' : 'outlined'}
					aria-pressed={on}
					aria-busy={busy}
					aria-label="Allumer, {device.name}"
					disabled={!ready || !available}
					onclick={() => onpower(device, !on)}
				>
					{on ? 'Allumé' : 'Éteint'}
				</Button>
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
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
	}

	div {
		min-width: 0;
		overflow-wrap: anywhere;
	}

	p {
		font-size: var(--text-s);
	}
</style>
