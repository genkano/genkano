<script lang="ts">
	import {
		Dialog,
		DialogBackdrop,
		DialogClose,
		DialogContent,
		DialogTitle
	} from '@ui-sdk/svelte/dialog';
	import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
	import type { Connection } from '#lib/connection.svelte.ts';
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import type { Device } from '#lib/model.ts';
	import { tabsOf } from '#lib/room.ts';
	import Button from './Button.svelte';
	import DeviceControl from './DeviceControl.svelte';
	import Icon from './Icon.svelte';

	interface Props {
		device: Device;
		connection: Connection;
		disabled: boolean;
	}

	/** Les réglages que l'extension range dans des onglets, dans leur propre fenêtre. */
	let { device, connection, disabled }: Props = $props();

	let open = $state(false);
	const { direct, tabs } = $derived(tabsOf(device.controls));
	/** Ce que fait l'appareil reste visible dans tous les onglets. */
	const facts = $derived(direct.filter(({ kind }) => kind === 'text'));
</script>

<Button
	variant="outlined"
	aria-haspopup="dialog"
	aria-label={`${t('Tous les réglages')}, ${device.name}`}
	onclick={() => (open = true)}
>
	{t('Tous les réglages')}
</Button>

<Dialog bind:open>
	<DialogBackdrop class="controls-veil" />
	<DialogContent class="controls-dialog">
		<header>
			<DialogTitle>{device.name}</DialogTitle>
			<DialogClose class="close" aria-label={t('Fermer')}><Icon name="close" /></DialogClose>
		</header>
		{#if facts.length > 0}
			<div class="facts" role="status">
				{#each facts as control (control.id)}
					<DeviceControl {device} {control} {connection} {disabled} />
				{/each}
			</div>
		{/if}
		{#if connection.live.problem}<p role="alert">{connection.live.problem}</p>{/if}
		<Tabs class="controls-tabs" defaultValue={tabs[0]?.name}>
			<TabsList class="names" aria-label={t('Réglages')}>
				{#each tabs as { name } (name)}
					<TabsTab class="tab" value={name}>{said(name)}</TabsTab>
				{/each}
			</TabsList>
			{#each tabs as { name, controls } (name)}
				<TabsPanel class="panel" value={name}>
					{#each controls as control (control.id)}
						<DeviceControl {device} {control} {connection} {disabled} />
					{/each}
				</TabsPanel>
			{/each}
		</Tabs>
	</DialogContent>
</Dialog>

<style>
	:global(.controls-veil) {
		position: fixed;
		inset: 0;
		background: color-mix(in srgb, var(--shadow) 55%, transparent);
	}

	/* Une hauteur fixe : changer d'onglet ne fait pas bouger la fenêtre. */
	:global(.controls-dialog) {
		/* Le réglage, dessiné pour un panneau foncé, prend les couleurs de la fenêtre. */
		--track: var(--floor);
		--on-panel-quiet: currentColor;

		position: fixed;
		inset: 0;
		display: flex;
		flex-direction: column;
		gap: var(--space-3);
		width: min(38rem, 100vw - var(--space-5));
		height: min(44rem, 100dvh - var(--space-6));
		margin: auto;
		padding: var(--space-5);
		border: 0;
		border-radius: var(--radius-large);
		background: var(--paper);
		color: var(--ink);
		box-shadow: var(--floating);
		overflow-wrap: anywhere;
	}

	:global(.controls-dialog[hidden]) {
		display: none;
	}

	header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-3);
	}

	header :global(h2) {
		font-size: var(--text-heading);
		font-weight: var(--strong);
	}

	header :global(.close) {
		display: grid;
		flex: none;
		width: var(--touch);
		height: var(--touch);
		margin-right: calc(-1 * var(--space-2));
		padding: 0;
		border: 0;
		border-radius: var(--round);
		background: transparent;
		color: inherit;
		place-items: center;
	}

	header :global(.close:hover) {
		background: var(--floor);
	}

	:global(.controls-tabs) {
		display: flex;
		flex: 1;
		flex-direction: column;
		gap: var(--space-4);
		min-height: 0;
	}

	:global(.controls-tabs .names) {
		display: flex;
		flex: none;
		gap: var(--space-1);
		margin-inline: calc(-1 * var(--space-5));
		padding-inline: var(--space-5);
		overflow-x: auto;
		scrollbar-width: none;
	}

	:global(.controls-tabs .tab) {
		flex: none;
		min-height: var(--touch);
		padding-inline: var(--space-3);
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		white-space: nowrap;
	}

	:global(.controls-tabs .tab:hover) {
		background: var(--floor);
	}

	:global(.controls-tabs .tab:focus-visible) {
		outline-offset: calc(var(--line) * -1);
	}

	:global(.controls-tabs .tab[aria-selected='true']) {
		background: var(--floor);
		color: var(--on-floor);
		font-weight: var(--strong);
	}

	:global(.controls-tabs .panel) {
		flex: 1;
		min-height: 0;
		margin-inline: calc(-1 * var(--space-5));
		padding: 0 var(--space-5) var(--space-3);
		overflow-y: auto;
	}

	:global(.controls-tabs .panel > * + *) {
		margin-top: var(--space-4);
	}
</style>
