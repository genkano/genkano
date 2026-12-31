<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import Button from './Button.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Source } from '#lib/model.ts';
	import { dangersOf } from '#lib/room.ts';

	const connection = getConnection();
	const { live, status } = $derived(connection);

	const ABSENT: Record<Source, string> = {
		zigbee: t('Zigbee2MQTT ne répond pas'),
		matter: t('Le serveur Matter ne répond pas'),
		esphome: t('ESPHome ne répond pas')
	};
	const absent = $derived(
		live.offline.length > 1 ? t('Aucun réseau ne répond') : ABSENT[live.offline[0]]
	);

	const notice = $derived(
		status === 'lost'
			? t('Connexion au serveur perdue. Nouvel essai en cours.')
			: status === 'open' && live.offline.length > 0
				? t('{absent}. Les valeurs de ses appareils peuvent être anciennes.', { absent })
				: null
	);

	const dangers = $derived(dangersOf(live));
</script>

<div class="notices">
	<div role="alert">
		{#each dangers as danger (danger)}<p class="danger">{danger}</p>{/each}
	</div>

	<div role="status">
		{#if notice}
			<p>{notice}</p>
		{/if}
		{#if live.problem}
			<p>
				{live.problem}
				<Button variant="plain" onclick={() => (live.problem = null)}>{t('Fermer')}</Button>
			</p>
		{/if}
	</div>
</div>

<style>
	/* Sans message, rien ne décale la page. */
	:global(main) > .notices {
		margin-bottom: calc(-1 * var(--space-4));
	}

	p {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		min-height: calc(var(--touch) + var(--space-2));
		margin-bottom: var(--space-4);
		padding: var(--space-1) var(--space-4);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
	}

	.danger {
		background: var(--alarm);
		color: var(--on-alarm);
		font-weight: var(--strong);
	}

	p :global(:focus-visible) {
		outline-color: var(--on-panel);
	}
</style>
