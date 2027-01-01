<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import type { Connection } from '#lib/connection.svelte.ts';
	import { readingText } from '#lib/format.ts';
	import type { Control, Device, Reading } from '#lib/model.ts';
	import { Setting } from '#lib/setting.svelte.ts';
	import Button from './Button.svelte';
	import Choice from './Choice.svelte';
	import Picker from './Picker.svelte';
	import Slider from './Slider.svelte';
	import Switch from './Switch.svelte';

	interface Props {
		device: Device;
		control: Control;
		connection: Connection;
		disabled: boolean;
	}

	/** Un réglage que l'extension de l'appareil décrit elle-même. */
	let { device, control, connection, disabled }: Props = $props();

	/** Au-delà, une liste qui s'ouvre prend moins de place. */
	const SIDE_BY_SIDE = 4;

	const name = $derived(said(control.name));
	const label = $derived(`${name}, ${device.name}`);

	/** La demande qui attend l'accord de la personne. */
	let asked = $state.raw<{ value?: Reading }>();

	function change(value?: Reading) {
		if (control.confirm) asked = { value };
		else connection.adjust(device.id, control.id, value);
	}

	function accept() {
		connection.adjust(device.id, control.id, asked?.value);
		asked = undefined;
	}

	const number = new Setting({
		reported: () =>
			typeof control.value === 'number'
				? control.value
				: control.kind === 'number'
					? control.min
					: 0,
		busy: () => asked !== undefined || Object.values(connection.live.pending).includes(device.id),
		send: change,
		mode: 'end'
	});
</script>

<div class="control">
	{#if control.kind === 'switch'}
		<div class="line">
			<span aria-hidden="true">{name}</span>
			<Switch {label} checked={control.value === true} {disabled} onchange={change} />
		</div>
	{:else if control.kind === 'choice'}
		{#if control.options.length <= SIDE_BY_SIDE}
			<Choice
				label={name}
				owner={device.name}
				options={control.options.map(({ value, label }) => ({ value, name: said(label) }))}
				value={typeof control.value === 'string' ? control.value : undefined}
				{disabled}
				onchange={change}
			/>
		{:else}
			<div class="line">
				<span aria-hidden="true">{name}</span>
				<Picker
					{label}
					options={control.options.map(({ value, label }) => ({ value, label: said(label) }))}
					value={typeof control.value === 'string' ? control.value : ''}
					{disabled}
					onchange={change}
				/>
			</div>
		{/if}
	{:else if control.kind === 'number'}
		<Slider
			label={name}
			owner={device.name}
			value={number.value}
			text={control.value === null && number.value === control.min
				? t('Inconnu')
				: readingText(control, number.value)}
			min={control.min}
			max={control.max}
			step={control.step}
			tint="plain"
			{disabled}
			onchange={(value) => number.set(value)}
		/>
	{:else if control.kind === 'button'}
		<Button variant="outlined" aria-label={label} {disabled} onclick={() => change()}>
			{name}
		</Button>
	{:else}
		<p class="line">
			<span>{name}</span>
			<strong>{typeof control.value === 'string' ? said(control.value) : t('Inconnu')}</strong>
		</p>
	{/if}

	{#if asked && control.confirm}
		<p role="status">{said(control.confirm)}</p>
		<div class="answers">
			<Button
				variant="outlined"
				aria-label={`${t('Annuler')}, ${label}`}
				onclick={() => (asked = undefined)}
			>
				{t('Annuler')}
			</Button>
			<Button
				variant="light"
				aria-label={`${t('Confirmer')}, ${label}`}
				confirm={`${label}. ${said(control.confirm)}`}
				{disabled}
				onclick={accept}
			>
				{t('Confirmer')}
			</Button>
		</div>
	{/if}
</div>

<style>
	.control {
		display: grid;
		gap: var(--space-3);
		min-width: 0;
		overflow-wrap: anywhere;
	}

	.line {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-3);
		min-height: var(--touch);
	}

	.line span {
		min-width: 0;
		font-weight: var(--strong);
	}

	strong {
		min-width: 0;
		font-weight: inherit;
		text-align: end;
	}

	.answers {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: var(--space-3);
	}
</style>
