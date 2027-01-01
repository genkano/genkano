<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import type { Connection } from '#lib/connection.svelte.ts';
	import { vacuumOf } from '#lib/live.ts';
	import type { Device } from '#lib/model.ts';
	import Button from './Button.svelte';

	interface Props {
		device: Device;
		connection: Connection;
		disabled: boolean;
	}

	/** Lancer, arrêter et renvoyer un aspirateur. */
	let { device, connection, disabled }: Props = $props();

	const vacuum = $derived(vacuumOf(connection.live, device.id));
	const cleaning = $derived(vacuum === 'cleaning');
	const name = $derived(device.name);
</script>

<Button
	variant="outlined"
	aria-label={t('Rentrer, {name}', { name })}
	disabled={disabled || vacuum === 'docked' || vacuum === 'returning'}
	onclick={() => connection.send(device.id, { command: 'set_vacuum', value: 'dock' })}
>
	{t('Rentrer')}
</Button>
<Button
	variant="light"
	aria-label={cleaning ? t('Pause, {name}', { name }) : t('Nettoyer, {name}', { name })}
	{disabled}
	onclick={() =>
		connection.send(device.id, { command: 'set_vacuum', value: cleaning ? 'pause' : 'clean' })}
>
	{cleaning ? t('Pause') : t('Nettoyer')}
</Button>
