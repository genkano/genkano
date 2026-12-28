<script lang="ts">
	import type { Connection } from '#lib/connection.svelte.ts';
	import { describe, MODES } from '#lib/format.ts';
	import { heatingModeOf, isOn, numberOf, switchOf } from '#lib/live.ts';
	import type { Capability, Device } from '#lib/model.ts';
	import { Setting } from '#lib/setting.svelte.ts';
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
	/** Du plus chaud au plus froid que le modèle accepte, en mireds. */
	const WARM = 500;
	const COOL = 153;
	const white = new Setting({
		reported: () => numberOf(live, device.id, 'color_temperature') ?? WARM,
		busy,
		send: (value) => connection.send(device.id, { command: 'set_color_temperature', value }),
		mode: 'live'
	});
	const cover = new Setting({
		reported: () => numberOf(live, device.id, 'cover_position') ?? 0,
		busy,
		send: (value) => connection.send(device.id, { command: 'set_cover_position', value }),
		mode: 'end'
	});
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
				['temperature', 'heating', 'consumption', 'battery', 'humidity'].includes(capability)
			)
			.map(describe)
	);
	const lines = $derived(available ? measures : ['Injoignable']);
</script>

<section aria-label="Réglage" aria-busy={busy()}>
	{#if has('brightness')}
		<Slider
			label={device.name}
			value={brightness.value}
			text={brightness.value === 0 ? 'Éteint' : `${brightness.value} %`}
			{disabled}
			onchange={(value) => brightness.set(value)}
		/>
	{:else if has('cover_position')}
		<Slider
			label={device.name}
			value={cover.value}
			text={cover.value === 0 ? 'Fermé' : `${cover.value} %`}
			{disabled}
			onchange={(value) => cover.set(value)}
		/>
	{:else}
		<h2>{device.name}</h2>
	{/if}

	{#if lines.length > 0}
		<p>{lines.join(', ')}</p>
	{/if}

	{#if has('color_temperature')}
		<!-- Le curseur va du blanc chaud au blanc froid, à l'inverse des mireds. -->
		<Slider
			label="Blanc"
			value={WARM + COOL - white.value}
			min={COOL}
			max={WARM}
			text="{Math.round(10_000 / white.value) * 100} K"
			tint="white"
			{disabled}
			onchange={(value) => white.set(WARM + COOL - value)}
		/>
	{/if}

	{#if has('target_temperature')}
		<Stepper
			label="Température voulue"
			value={describe({ capability: 'temperature', value: heating.value })}
			disabled={disabled || mode === 'off'}
			onchange={(direction) => {
				const { min, max, step } = thermostat;
				heating.set(Math.min(Math.max(heating.value + direction * step, min), max));
			}}
		/>
	{/if}

	{#if has('heating_mode')}
		<div class="actions" role="group" aria-label="Mode de chauffage">
			{#each thermostat.modes as choice (choice)}
				<button
					type="button"
					class={{ main: mode === choice }}
					aria-pressed={mode === choice}
					{disabled}
					onclick={() => connection.send(device.id, { command: 'set_heating_mode', value: choice })}
				>
					{MODES[choice]}
				</button>
			{/each}
		</div>
	{/if}

	{#if has('lock')}
		<p role="status">
			{#if jammed}
				Le pêne est bloqué. Vérifie que la porte est bien fermée.
			{:else if unlocking && locked !== false}
				La porte pourra être ouverte de l’extérieur.
			{:else if locked !== undefined}
				{describe({ capability: 'lock', value: locked })}
			{/if}
		</p>
	{/if}

	<div class="actions">
		{#if has('power')}
			<button type="button" {disabled} onclick={() => connection.power(device.id, !on)}>
				{on ? 'Éteindre' : 'Allumer'}
			</button>
		{/if}
		{#if has('brightness')}
			<button
				type="button"
				class="main"
				disabled={disabled || brightness.value === 100}
				onclick={() => brightness.set(100)}
			>
				Plein feu
			</button>
		{/if}
		{#if has('cover_position')}
			<button type="button" disabled={disabled || cover.value === 0} onclick={() => cover.set(0)}>
				Fermer
			</button>
			<button
				type="button"
				class="main"
				disabled={disabled || cover.value === 100}
				onclick={() => cover.set(100)}
			>
				Ouvrir
			</button>
		{/if}
		{#if has('lock')}
			{#if locked !== false && unlocking}
				<button type="button" onclick={() => (unlocking = false)}>Annuler</button>
				<button type="button" class="main" {disabled} onclick={() => setLock(false)}>
					Confirmer
				</button>
			{:else}
				{#if locked !== false}
					<button type="button" {disabled} onclick={() => (unlocking = true)}>Déverrouiller</button>
				{/if}
				{#if locked !== true || jammed}
					<button type="button" class="main" {disabled} onclick={() => setLock(true)}>
						Verrouiller
					</button>
				{/if}
			{/if}
		{/if}
	</div>
</section>

<style>
	section {
		display: grid;
		gap: var(--space-4);
		padding: var(--space-5);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
	}

	section :focus-visible {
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

	button {
		min-height: calc(var(--touch) + var(--space-1));
		border: var(--line) solid var(--on-panel-quiet);
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		font-weight: var(--strong);
	}

	.main {
		border-color: var(--light);
		background: var(--light);
		color: var(--on-light);
	}

	button:disabled {
		opacity: 0.55;
		cursor: default;
	}
</style>
