<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { commandKey, commandNumber, commandsOf } from '#lib/automation.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Command, Device, Order } from '#lib/model.ts';
	import DeviceWord from './DeviceWord.svelte';
	import QuantityWord from './QuantityWord.svelte';
	import Word from './Word.svelte';

	/** Une commande et son appareil, dans une automatisation ou une scène. */
	let { order, onchange }: { order: Order; onchange: (order: Order) => void } = $props();

	const connection = getConnection();
	const device = $derived(connection.live.home.devices.find(({ id }) => id === order.device));
	const choices = $derived(device ? commandsOf(device) : []);
	const number = $derived(commandNumber(order));

	const send = (command: Command, id = order.device) => onchange({ device: id, ...command });

	function chooseDevice(next: Device) {
		const known = commandsOf(next);
		const same = known.some(({ key }) => key === commandKey(order));
		const { command, value } = order;
		send(same ? ({ command, value } as Command) : known[0].value, next.id);
	}
</script>

{#if order.device}
	<Word
		label={t('Commande')}
		value={commandKey(order)}
		options={choices.map(({ key, label }) => ({ value: key, label }))}
		onchange={(key) => {
			const next = choices.find((choice) => choice.key === key);
			if (next) send(next.value);
		}}
	/>
{:else}
	{t('commander')}
{/if}
<DeviceWord
	device={order.device}
	keep={(device) => commandsOf(device).length > 0}
	onchange={chooseDevice}
/>
{#if number}
	{t('à')}
	<QuantityWord
		{...number}
		thermostat={device?.thermostat}
		onchange={(value) => send({ command: order.command, value } as Command)}
	/>
{/if}
