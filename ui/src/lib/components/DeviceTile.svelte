<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import type { Connection } from '#lib/connection.svelte.ts';
	import { heatingModeOf, isOn, numberOf } from '#lib/live.ts';
	import type { Device } from '#lib/model.ts';
	import { controlIcon, glanceOf, isActive, tabsOf } from '#lib/room.ts';
	import { Setting } from '#lib/setting.svelte.ts';
	import Camera from './Camera.svelte';
	import ControlsDialog from './ControlsDialog.svelte';
	import DeviceMap from './DeviceMap.svelte';
	import DeviceControl from './DeviceControl.svelte';
	import Icon from './Icon.svelte';
	import LightButton from './LightButton.svelte';
	import Stepper from './Stepper.svelte';
	import VacuumButtons from './VacuumButtons.svelte';

	interface Props {
		device: Device;
		connection: Connection;
	}

	let { device, connection }: Props = $props();

	const { live, ready } = $derived(connection);
	const glance = $derived(glanceOf(live, device));
	const icon = $derived(controlIcon(device) ?? 'device');
	const active = $derived(glance.available && isActive(live, device));
	const switched = $derived(device.capabilities.includes('power'));
	const disabled = $derived(!ready || !glance.available);
	const limits = $derived(device.thermostat);
	const busy = () => Object.values(live.pending).includes(device.id);

	const target = $derived(numberOf(live, device.id, 'target_temperature'));
	const { direct, tabs } = $derived(tabsOf(device.controls));
	const details = $derived(
		limits || !glance.target ? glance.details : [glance.target, ...glance.details]
	);
	const wanted = new Setting({
		reported: () => target ?? 0,
		busy,
		send: (value) => connection.send(device.id, { command: 'set_target_temperature', value }),
		mode: 'end'
	});
</script>

<li class={{ lit: switched && active, away: !glance.available }} aria-busy={busy()}>
	<div class="head">
		{#if switched}
			<LightButton
				label={t('Allumer, {name}', { name: device.name })}
				{icon}
				on={isOn(live, device.id)}
				busy={busy()}
				{disabled}
				onchange={(on) => connection.power(device.id, on)}
			/>
		{:else}
			<span class={['icon', { active }]}><Icon name={icon} /></span>
		{/if}
		<strong>{device.name}</strong>
		{#if glance.status}<span class={['status', { active: active && !switched }]}>
				{glance.status}
			</span>{/if}
	</div>
	{#if device.camera}<Camera {device} {disabled} />{/if}
	{#if glance.value || (limits && target !== undefined)}
		<div class="main">
			{#if glance.value}<p class="value">{glance.value}</p>{/if}
			{#if limits && target !== undefined}
				<Stepper
					label={t('Température voulue')}
					owner={device.name}
					value={wanted.value / 10}
					min={limits.min / 10}
					max={limits.max / 10}
					step={limits.step / 10}
					unit="celsius"
					disabled={disabled || heatingModeOf(live, device.id) === 'off'}
					onchange={(value) => wanted.set(Math.round(value * 10))}
				/>
			{/if}
		</div>
	{/if}
	{#if device.capabilities.includes('vacuum')}
		<div class="orders"><VacuumButtons {device} {connection} {disabled} /></div>
	{/if}
	{#if device.map}
		<details>
			<summary aria-label="{t('Voir le plan')}, {device.name}">{t('Voir le plan')}</summary>
			<DeviceMap {device} map={device.map} {connection} {disabled} />
		</details>
	{/if}
	{#if tabs.length > 0}
		<div class="controls">
			{#each direct as control (control.id)}
				<DeviceControl {device} {control} {connection} {disabled} />
			{/each}
			<ControlsDialog {device} {connection} {disabled} />
		</div>
	{:else if device.controls}
		<details>
			<summary aria-label="{t('Réglages')}, {device.name}">{t('Réglages')}</summary>
			<div class="controls">
				{#each device.controls as control (control.id)}
					<DeviceControl {device} {control} {connection} {disabled} />
				{/each}
			</div>
		</details>
	{/if}
	{#if details.length > 0}
		<ul>
			{#each details as detail (detail)}<li>{detail}</li>{/each}
		</ul>
	{/if}
</li>

<style>
	li {
		/* Le réglage, dessiné pour un panneau foncé, prend les couleurs de la carte. */
		--track: var(--floor);
		--on-panel-quiet: currentColor;

		display: flex;
		flex-direction: column;
		gap: var(--space-3);
		min-width: 0;
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		color: var(--ink);
		box-shadow: var(--raised);
		overflow-wrap: anywhere;
		transition: background var(--lighting) var(--ease);
	}

	.lit {
		background: var(--light);
		color: var(--on-light);
	}

	.away {
		background: transparent;
		box-shadow: inset 0 0 0 var(--hairline) var(--edge);
	}

	.head {
		display: flex;
		align-items: center;
		gap: var(--space-3);
	}

	strong {
		flex: 1;
		min-width: 0;
		font-weight: var(--strong);
		line-height: 1.2;
	}

	.icon {
		display: grid;
		flex: none;
		width: var(--touch);
		height: var(--touch);
		border-radius: var(--round);
		background: var(--floor);
		color: var(--on-floor);
		place-items: center;
		transition: background var(--lighting) var(--ease);
	}

	.status {
		flex: none;
		font-size: var(--text-s);
	}

	.status.active {
		padding: var(--space-1) var(--space-3);
		border-radius: var(--radius);
		font-weight: var(--strong);
	}

	.active {
		background: var(--light);
		color: var(--on-light);
	}

	.main {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: flex-end;
		gap: var(--space-3);
	}

	.main :global(.stepper) {
		flex: 1;
		min-width: 9.5rem;
		max-width: 12rem;
	}

	.orders {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	.value {
		min-height: var(--touch);
		align-content: center;
		font-size: var(--text-xl);
		font-weight: var(--strong);
		font-variant-numeric: tabular-nums;
		line-height: 1.1;
	}

	summary {
		min-height: var(--touch);
		align-content: center;
		font-weight: var(--strong);
		cursor: pointer;
	}

	.controls {
		display: grid;
		gap: var(--space-4);
	}

	ul {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-1) var(--space-4);
		margin: auto 0 0;
		padding: 0;
		font-size: var(--text-s);
		list-style: none;
	}

	ul li {
		display: block;
		padding: 0;
		border-radius: 0;
		background: none;
		color: inherit;
		box-shadow: none;
	}
</style>
