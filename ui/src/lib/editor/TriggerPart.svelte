<script lang="ts">
	import { isNumber, triggerKey, triggersOf } from '#lib/automation.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Device, SunEvent, Trigger } from '#lib/model.ts';
	import DayWords from './DayWords.svelte';
	import DeviceWord from './DeviceWord.svelte';
	import DurationWord from './DurationWord.svelte';
	import HeldWord from './HeldWord.svelte';
	import QuantityWord from './QuantityWord.svelte';
	import TimeWord from './TimeWord.svelte';
	import Word from './Word.svelte';

	/** Le décalage le plus long avec le soleil, en secondes. */
	const FARTHEST = 6 * 60 * 60;

	let { trigger = $bindable() }: { trigger: Trigger } = $props();

	const connection = getConnection();
	const id = $derived('device' in trigger ? trigger.device : undefined);
	const device = $derived(connection.live.home.devices.find((known) => known.id === id));
	const measure = $derived(
		trigger.on === 'state' && isNumber(trigger.test) ? trigger.test : undefined
	);
	const choices = $derived(device ? triggersOf(device) : []);

	/** Garde ce qui a encore un sens pour le nouvel appareil. */
	function chooseDevice(next: Device) {
		if (!('device' in trigger)) return;
		const key = triggerKey(trigger);
		const known = triggersOf(next);
		if (device && known.some((choice) => choice.key === key)) trigger.device = next.id;
		else trigger = known[0].value;
	}

	function chooseEvent(key: string) {
		const next = choices.find((choice) => choice.key === key)?.value;
		if (!next) return;
		const held_s = 'held_s' in trigger ? trigger.held_s : undefined;
		trigger = held_s && next.on !== 'action' ? { ...next, held_s } : next;
	}

	function shift(sign: number, seconds: number) {
		if (trigger.on !== 'sun') return;
		trigger.offset_min = sign * Math.max(1, Math.round(Math.min(FARTHEST, seconds) / 60));
	}
</script>

{#if 'device' in trigger}
	<DeviceWord device={trigger.device} keep={() => true} onchange={chooseDevice} />
	{#if trigger.device}
		<Word
			label="Ce qui se passe"
			value={triggerKey(trigger)}
			options={choices.map(({ key, label }) => ({ value: key, label }))}
			onchange={chooseEvent}
		/>
	{/if}
	{#if measure}
		<QuantityWord
			capability={measure.capability}
			value={measure.value}
			onchange={(value) => (measure.value = value)}
		/>
	{/if}
{:else if trigger.on === 'time'}
	il est <TimeWord label="Heure" bind:value={trigger.at} />
{:else if trigger.on === 'sun'}
	{const offset = $derived(trigger.offset_min ?? 0)}
	le soleil
	<Word
		label="Moment du soleil"
		value={trigger.event}
		options={[
			{ value: 'sunrise', label: 'se lève' },
			{ value: 'sunset', label: 'se couche' }
		]}
		onchange={(event) => {
			if (trigger.on === 'sun') trigger.event = event as SunEvent;
		}}
	/>
	<Word
		label="Décalage"
		value={String(Math.sign(offset))}
		options={[
			{ value: '0', label: 'à l’instant' },
			{ value: '-1', label: 'en avance de' },
			{ value: '1', label: 'en retard de' }
		]}
		onchange={(sign) => {
			if (trigger.on !== 'sun') return;
			if (sign === '0') delete trigger.offset_min;
			else shift(Number(sign), Math.abs(offset || 30) * 60);
		}}
	/>
	{#if offset}
		<DurationWord
			seconds={Math.abs(offset) * 60}
			onchange={(seconds) => shift(Math.sign(offset), seconds)}
		/>
	{/if}
{:else}
	<Word
		label="Qui"
		value={String(trigger.home)}
		options={[
			{ value: 'true', label: 'la première personne rentre' },
			{ value: 'false', label: 'la dernière personne part' }
		]}
		onchange={(home) => {
			if (trigger.on === 'presence') trigger.home = home === 'true';
		}}
	/>
{/if}

{#if trigger.on === 'time' || trigger.on === 'sun'}
	<DayWords
		days={trigger.days}
		onchange={(days) => {
			if (trigger.on === 'time' || trigger.on === 'sun') trigger.days = days;
		}}
	/>
{:else if trigger.on !== 'action' && (trigger.on === 'presence' || trigger.device)}
	<HeldWord
		seconds={trigger.held_s}
		onchange={(seconds) => {
			if (trigger.on !== 'action' && trigger.on !== 'time' && trigger.on !== 'sun') {
				trigger.held_s = seconds;
			}
		}}
	/>
{/if}
