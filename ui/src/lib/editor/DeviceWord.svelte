<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { deviceName, roomName } from '#lib/automation.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Device } from '#lib/model.ts';
	import Word from './Word.svelte';

	interface Props {
		device: string;
		/** Garde les appareils utiles ici. */
		keep: (device: Device) => boolean;
		onchange: (device: Device) => void;
	}

	let { device, keep, onchange }: Props = $props();

	const connection = getConnection();
	const home = $derived(connection.live.home);
	const options = $derived(
		home.devices.filter(keep).map((known) => ({
			value: known.id,
			label: known.name,
			group: roomName(home, known) ?? t('Sans place sur le plan')
		}))
	);
</script>

<Word
	label={t('Appareil')}
	value={device}
	{options}
	text={deviceName(home, device)}
	onchange={(id) => {
		const chosen = home.devices.find((known) => known.id === id);
		if (chosen) onchange(chosen);
	}}
/>
