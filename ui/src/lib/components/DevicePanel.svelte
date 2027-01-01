<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import type { Connection } from '#lib/connection.svelte.ts';
	import { colorName } from '#lib/color.ts';
	import { describe, MODES } from '#lib/format.ts';
	import { colorOf, heatingModeOf, isOn, numberOf, switchOf, vacuumOf } from '#lib/live.ts';
	import type { Capability, Device } from '#lib/model.ts';
	import { tabsOf } from '#lib/room.ts';
	import { Setting } from '#lib/setting.svelte.ts';
	import Button from './Button.svelte';
	import Camera from './Camera.svelte';
	import Choice from './Choice.svelte';
	import ControlsDialog from './ControlsDialog.svelte';
	import DeviceControl from './DeviceControl.svelte';
	import Slider from './Slider.svelte';
	import Stepper from './Stepper.svelte';

	interface Props {
		device: Device;
		connection: Connection;
	}

	let { device, connection }: Props = $props();

	const live = $derived(connection.live);
	const available = $derived(!live.unavailable.includes(device.id));
	const disabled = $derived(!connection.ready || !available);
	const on = $derived(isOn(live, device.id));
	const locked = $derived(switchOf(live, device.id, 'lock'));
	const jammed = $derived(switchOf(live, device.id, 'lock_jammed') === true);
	const mode = $derived(heatingModeOf(live, device.id));
	const thermostat = $derived(device.thermostat ?? { min: 50, max: 350, step: 5, modes: [] });
	const { direct, tabs } = $derived(tabsOf(device.controls));
	/** Déverrouiller une porte demande une confirmation. */
	let unlocking = $state(false);
	const has = (capability: Capability) => device.capabilities.includes(capability);
	const busy = () => Object.values(live.pending).includes(device.id);

	const brightness = new Setting({
		reported: () => (on ? (numberOf(live, device.id, 'brightness') ?? 0) : 0),
		busy,
		send: (value) => connection.send(device.id, { command: 'set_brightness', value }),
		mode: 'live'
	});
	/** Les appareils comptent en mireds, l'écran en kelvins. */
	const kelvins = (mireds: number) => Math.min(Math.round(10_000 / mireds) * 100, COOL);
	const WARM = 2000;
	const COOL = 6500;
	const white = new Setting({
		reported: () => kelvins(numberOf(live, device.id, 'color_temperature') ?? 500),
		busy,
		send: (value) =>
			connection.send(device.id, {
				command: 'set_color_temperature',
				value: Math.round(1_000_000 / value)
			}),
		mode: 'live'
	});
	const color = $derived(colorOf(live, device.id) ?? { hue: 0, saturation: 0 });
	const hue = new Setting({
		reported: () => color.hue,
		busy,
		// Changer la teinte d'une lampe blanche doit se voir.
		send: (value) =>
			connection.send(device.id, {
				command: 'set_color',
				value: { hue: value, saturation: strength.value || 100 }
			}),
		mode: 'live'
	});
	const strength = new Setting({
		reported: () => color.saturation,
		busy,
		send: (value) =>
			connection.send(device.id, {
				command: 'set_color',
				value: { hue: hue.value, saturation: value }
			}),
		mode: 'live'
	});
	const cover = new Setting({
		reported: () => numberOf(live, device.id, 'cover_position') ?? 0,
		busy,
		send: (value) => connection.send(device.id, { command: 'set_cover_position', value }),
		mode: 'end'
	});
	const volume = new Setting({
		reported: () => numberOf(live, device.id, 'volume') ?? 0,
		busy,
		send: (value) => connection.send(device.id, { command: 'set_volume', value }),
		mode: 'end'
	});
	const playing = $derived(switchOf(live, device.id, 'playing') === true);
	const vacuum = $derived(vacuumOf(live, device.id));
	const heating = new Setting({
		reported: () => numberOf(live, device.id, 'target_temperature') ?? 200,
		busy,
		send: (value) => connection.send(device.id, { command: 'set_target_temperature', value }),
		mode: 'end'
	});

	function setLock(value: boolean) {
		unlocking = false;
		connection.send(device.id, { command: 'set_lock', value });
	}

	/** Les mesures de l'appareil, sans ce que le panneau montre déjà. */
	const measures = $derived(
		(live.states[device.id] ?? [])
			.filter(({ capability }) =>
				['vacuum', 'temperature', 'heating', 'consumption', 'battery', 'humidity'].includes(
					capability
				)
			)
			.map(describe)
	);
	const lines = $derived(available ? measures : [t('Injoignable')]);
</script>

<section aria-label={t('Réglage')} aria-busy={busy()}>
	{#if has('brightness')}
		<Slider
			label={device.name}
			value={brightness.value}
			text={brightness.value === 0 ? t('Éteint') : t('{value} %', { value: brightness.value })}
			{disabled}
			onchange={(value) => brightness.set(value)}
		/>
	{:else if has('cover_position')}
		<Slider
			label={device.name}
			value={cover.value}
			text={cover.value === 0 ? t('Fermé') : t('{value} %', { value: cover.value })}
			{disabled}
			onchange={(value) => cover.set(value)}
		/>
	{:else}
		<h2>{device.name}</h2>
	{/if}

	{#if lines.length > 0}
		<p>{lines.join(', ')}</p>
	{/if}

	{#if device.camera}<Camera {device} {disabled} />{/if}

	{#if has('color_temperature')}
		<Slider
			label={t('Blanc')}
			value={white.value}
			min={WARM}
			max={COOL}
			step={100}
			text="{white.value} K"
			tint="white"
			{disabled}
			onchange={(value) => white.set(value)}
		/>
	{/if}

	{#if has('color')}
		<Slider
			label={t('Couleur')}
			value={hue.value}
			max={359}
			text={colorName({ hue: hue.value, saturation: strength.value })}
			tint="lamp-hue"
			{disabled}
			onchange={(value) => hue.set(value)}
		/>
		<Slider
			label={t('Intensité de la couleur')}
			value={strength.value}
			text={t('{value} %', { value: strength.value })}
			tint="lamp-strength"
			hue={hue.value}
			{disabled}
			onchange={(value) => strength.set(value)}
		/>
	{/if}

	{#if has('target_temperature')}
		<Stepper
			label={t('Température voulue')}
			value={heating.value / 10}
			min={thermostat.min / 10}
			max={thermostat.max / 10}
			step={thermostat.step / 10}
			unit="celsius"
			disabled={disabled || mode === 'off'}
			onchange={(value) => heating.set(Math.round(value * 10))}
		/>
	{/if}

	{#if has('heating_mode')}
		<Choice
			label={t('Mode de chauffage')}
			quiet
			options={thermostat.modes.map((value) => ({ value, name: MODES[value] }))}
			value={mode}
			{disabled}
			onchange={(value) => connection.send(device.id, { command: 'set_heating_mode', value })}
		/>
	{/if}

	{#if has('volume')}
		<Slider
			label={t('Volume')}
			value={volume.value}
			text={volume.value === 0 ? t('Muet') : t('{value} %', { value: volume.value })}
			disabled={disabled || (has('power') && !on)}
			onchange={(value) => volume.set(value)}
		/>
	{/if}

	{#if has('lock')}
		<p role="status">
			{#if jammed}
				{t('Le pêne est bloqué. Vérifie que la porte est bien fermée.')}
			{:else if unlocking && locked !== false}
				{t('La porte pourra être ouverte de l’extérieur.')}
			{:else if locked !== undefined}
				{describe({ capability: 'lock', value: locked })}
			{/if}
		</p>
	{/if}

	{#each direct as control (control.id)}
		<DeviceControl {device} {control} {connection} {disabled} />
	{/each}
	{#if tabs.length > 0}<ControlsDialog {device} {connection} {disabled} />{/if}

	<div class="actions">
		{#if has('power')}
			<Button variant="outlined" {disabled} onclick={() => connection.power(device.id, !on)}>
				{on ? t('Éteindre') : t('Allumer')}
			</Button>
		{/if}
		{#if has('playing')}
			<Button
				variant="light"
				{disabled}
				onclick={() => connection.send(device.id, { command: 'set_playing', value: !playing })}
			>
				{playing ? t('Pause') : t('Lecture')}
			</Button>
		{/if}
		{#if has('vacuum')}
			<Button
				variant="outlined"
				disabled={disabled || vacuum === 'docked' || vacuum === 'returning'}
				onclick={() => connection.send(device.id, { command: 'set_vacuum', value: 'dock' })}
			>
				{t('Rentrer')}
			</Button>
			{#if vacuum === 'cleaning'}
				<Button
					variant="light"
					{disabled}
					onclick={() => connection.send(device.id, { command: 'set_vacuum', value: 'pause' })}
				>
					{t('Pause')}
				</Button>
			{:else}
				<Button
					variant="light"
					{disabled}
					onclick={() => connection.send(device.id, { command: 'set_vacuum', value: 'clean' })}
				>
					{t('Nettoyer')}
				</Button>
			{/if}
		{/if}
		{#if has('brightness')}
			<Button
				variant="light"
				disabled={disabled || brightness.value === 100}
				onclick={() => brightness.set(100)}
			>
				{t('Plein feu')}
			</Button>
		{/if}
		{#if has('cover_position')}
			<Button
				variant="outlined"
				disabled={disabled || cover.value === 0}
				onclick={() => cover.set(0)}
			>
				{t('Fermer')}
			</Button>
			<Button
				variant="light"
				disabled={disabled || cover.value === 100}
				onclick={() => cover.set(100)}
			>
				{t('Ouvrir')}
			</Button>
		{/if}
		{#if has('lock')}
			{#if locked !== false && unlocking}
				<Button variant="outlined" onclick={() => (unlocking = false)}>{t('Annuler')}</Button>
				<Button
					variant="light"
					confirm={t('Déverrouiller {name}. La porte pourra être ouverte de l’extérieur.', {
						name: device.name
					})}
					{disabled}
					onclick={() => setLock(false)}
				>
					{t('Confirmer')}
				</Button>
			{:else}
				{#if locked !== false}
					<Button variant="outlined" {disabled} onclick={() => (unlocking = true)}>
						{t('Déverrouiller')}
					</Button>
				{/if}
				{#if locked !== true || jammed}
					<Button variant="light" {disabled} onclick={() => setLock(true)}>
						{t('Verrouiller')}
					</Button>
				{/if}
			{/if}
		{/if}
	</div>
</section>

<style>
	section {
		display: grid;
		gap: var(--space-5);
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--panel);
		color: var(--on-panel);
		box-shadow: var(--raised);
	}

	section :global(:focus-visible) {
		outline-color: var(--on-panel);
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	p {
		color: var(--on-panel-quiet);
	}

	.actions {
		display: grid;
		grid-auto-columns: minmax(0, 1fr);
		grid-auto-flow: column;
		gap: var(--space-3);
	}

	.actions:empty {
		display: none;
	}
</style>
