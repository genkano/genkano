<script lang="ts">
	import { LOCALE, t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import { roomName } from '#lib/automation.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Member } from '#lib/live.ts';
	import type { Capability } from '#lib/model.ts';
	import Picker from './Picker.svelte';

	/** Ce qu'un écran ESPHome demande, et l'appareil de la maison qui répond. */
	let { node, path, disabled }: { node: Member; path: string; disabled: boolean } = $props();

	const connection = getConnection();
	let busy = $state(false);
	let problem = $state<string | null>(null);

	const NONE = 'none';
	/** Un appareil de la maison, distinct de `NONE` quel que soit son identifiant. */
	const PREFIX = 'device:';

	/** Ce qu'un nom comme `light.salon` demande au moins. Un autre nom laisse le choix. */
	const NEEDED: Record<string, Capability[]> = {
		light: ['power', 'brightness', 'color'],
		switch: ['power'],
		cover: ['cover_position'],
		climate: ['target_temperature', 'heating_mode'],
		lock: ['lock']
	};

	function choices(name: string, chosen: string | null) {
		const needed = NEEDED[name.split('.')[0]];
		const { home } = connection.live;
		const devices = home.devices
			.filter(
				({ id, capabilities }) =>
					id === chosen || !needed || capabilities.some((one) => needed.includes(one))
			)
			.map((device) => ({
				value: PREFIX + device.id,
				label: device.name,
				group: roomName(home, device) ?? t('Pas encore placés')
			}))
			.sort((a, b) => a.group.localeCompare(b.group, LOCALE, { numeric: true }));
		return [{ value: NONE, label: t('rien') }, ...devices];
	}

	async function link(name: string, value: string) {
		busy = true;
		const device = value === NONE ? null : value.slice(PREFIX.length);
		problem = await request('PUT', `${path}/links`, { name, device });
		busy = false;
	}
</script>

<div class="links" role="group" aria-label={t('Ce que {name} commande', { name: node.name })}>
	<p>
		{t(
			'Cet appareil a un écran ou des boutons qui demandent ces noms. Choisis ce que chacun montre et commande dans la maison.'
		)}
	</p>
	<dl>
		{#each node.calls ?? [] as { name, device } (name)}
			<div>
				<dt>{name}</dt>
				<dd>
					<Picker
						label={t('{name} sur {screen}', { name, screen: node.name })}
						value={device === null ? NONE : PREFIX + device}
						options={choices(name, device)}
						disabled={disabled || busy}
						onchange={(value) => link(name, value)}
					/>
				</dd>
			</div>
		{/each}
	</dl>
	<p role="alert">{problem}</p>
</div>

<style>
	.links {
		display: grid;
		gap: var(--space-3);
	}

	p {
		font-size: var(--text-s);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}

	[role='alert']:empty {
		display: none;
	}

	dl {
		display: grid;
		gap: var(--space-2);
		margin: 0;
	}

	dl > div {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-1) var(--space-4);
	}

	dt {
		min-width: 0;
		font-weight: var(--strong);
		overflow-wrap: anywhere;
	}

	dd {
		min-width: 0;
		margin: 0;
	}
</style>
