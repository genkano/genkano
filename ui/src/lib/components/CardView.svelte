<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import { cardName, type Known } from '#lib/board.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { pared } from '#lib/details.ts';
	import { lampsOf, lightShare, roomLight } from '#lib/lighting.ts';
	import { unlocking } from '#lib/automation.ts';
	import { isOn, numberOf, shownOf, switchOf, vacuumOf } from '#lib/live.ts';
	import type { Card } from '#lib/model.ts';
	import { bound, climateOf, controlIcon, glanceOf, isActive, valuesOf } from '#lib/room.ts';
	import CurveCard from './CurveCard.svelte';
	import ExtensionTile from './ExtensionTile.svelte';
	import DevicePanel from './DevicePanel.svelte';
	import FloorPlan from './FloorPlan.svelte';
	import Tile from './Tile.svelte';

	let { card, known }: { card: Card; known: Known } = $props();

	const connection = getConnection();
	const { live, ready } = $derived(connection);
	const name = $derived(cardName(card, known));
	const device = $derived.by(() => {
		const found =
			'device' in card ? live.home.devices.find(({ id }) => id === card.device) : undefined;
		return found && pared(found);
	});
	const floor = $derived(
		card.card === 'floor' ? live.home.floors.find(({ id }) => id === card.floor) : undefined
	);

	const shown = $derived(
		card.card === 'extension'
			? known.cards.find(({ extension, id }) => extension === card.extension && id === card.id)
			: undefined
	);

	/** Un thermostat ou un capteur de climat montre sa température en grand. */
	const glance = $derived(
		device?.capabilities.includes('temperature') ? glanceOf(live, device) : undefined
	);

	const busy = (id: string) => Object.values(live.pending).includes(id);

	/** L'interrupteur d'une petite carte. Une serrure demande la grande, qui confirme. */
	const action = $derived.by(() => {
		if (!device) return undefined;
		const { id, name, capabilities } = device;
		const icon = controlIcon(device);
		if (!icon) return undefined;
		if (capabilities.includes('power')) {
			const on = isOn(live, id);
			return {
				label: t('Allumer, {name}', { name }),
				icon,
				pressed: on,
				run: () => connection.power(id, !on)
			};
		}
		if (capabilities.includes('cover_position')) {
			const open = (numberOf(live, id, 'cover_position') ?? 0) > 0;
			return {
				label: `${open ? t('Fermer') : t('Ouvrir')}, ${name}`,
				icon,
				run: () => connection.send(id, { command: 'set_cover_position', value: open ? 0 : 100 })
			};
		}
		if (capabilities.includes('playing')) {
			const playing = switchOf(live, id, 'playing') === true;
			return {
				label: playing ? t('Pause, {name}', { name }) : t('Lecture, {name}', { name }),
				icon,
				run: () => connection.send(id, { command: 'set_playing', value: !playing })
			};
		}
		if (capabilities.includes('vacuum')) {
			const cleaning = vacuumOf(live, id) === 'cleaning';
			return {
				label: cleaning ? t('Pause, {name}', { name }) : t('Nettoyer, {name}', { name }),
				icon,
				run: () =>
					connection.send(id, { command: 'set_vacuum', value: cleaning ? 'pause' : 'clean' })
			};
		}
		return undefined;
	});

	const lamps = $derived(lampsOf(live));
	const room = $derived.by(() => {
		if (card.card !== 'room') return undefined;
		const id = card.room;
		const own = lamps.filter((lamp) => lamp.room === id);
		const light = roomLight(own);
		const climate = climateOf(
			live,
			shownOf(live).filter(({ placement }) => placement?.room === id)
		);
		return {
			id,
			light,
			text: bound(
				[
					...(own.length > 0 ? [light > 0 ? t('Lumière {light} %', { light }) : t('Éteint')] : []),
					...climate
				].join(', ')
			),
			hasLamps: own.length > 0,
			available: own.some((lamp) => lamp.available),
			busy: own.some((lamp) => lamp.busy)
		};
	});

	const scene = $derived(
		card.card === 'scene' ? known.scenes.find(({ id }) => id === card.scene) : undefined
	);
	let applying = $state(false);
	async function apply(scene: number) {
		if (applying) return;
		applying = true;
		live.problem = await request('POST', `scenes/${scene}/run`);
		applying = false;
	}
</script>

{#if shown}
	<ExtensionTile card={shown} />
{:else if card.card === 'extension'}
	<Tile
		title={t('Rien à montrer')}
		text={t('L’extension de cette carte est arrêtée ou retirée.')}
	/>
{:else if name === undefined}
	<Tile title={t('Introuvable')} text={t('Ce que montrait cette carte n’existe plus.')} />
{:else if card.card === 'device' && device}
	{#if card.full}
		<DevicePanel {device} {connection} />
	{:else}
		<Tile
			title={name}
			text={glance
				? [glance.status, glance.target, ...glance.details].filter(Boolean).join(', ')
				: valuesOf(live, device)}
			value={glance?.value}
			href={device.placement
				? `/piece/?id=${encodeURIComponent(device.placement.room)}`
				: undefined}
			share={isActive(live, device) ? 100 : 0}
			{action}
			busy={busy(device.id)}
			disabled={!ready || live.unavailable.includes(device.id)}
		/>
	{/if}
{:else if card.card === 'room' && room}
	<Tile
		title={name}
		text={room.text}
		href="/piece/?id={encodeURIComponent(room.id)}"
		share={lightShare(room.light)}
		action={room.hasLamps
			? {
					label: t('Lumière, {name}', { name }),
					icon: 'lamp',
					pressed: room.light > 0,
					run: () => connection.light(room.id, room.light === 0)
				}
			: undefined}
		busy={room.busy}
		disabled={!ready || !room.available}
	/>
{:else if card.card === 'scene'}
	<Tile
		title={name}
		text={t('Scène')}
		action={{
			label: t('Appliquer {name}', { name }),
			icon: 'scene',
			confirm: scene && unlocking(scene),
			run: () => apply(card.scene)
		}}
		busy={applying}
		disabled={!ready}
	/>
{:else if card.card === 'curve'}
	<CurveCard {card} label={name} />
{:else if floor}
	<FloorPlan {floor} {lamps} {ready} ontoggle={(room, on) => connection.light(room.id, on)} />
{/if}
