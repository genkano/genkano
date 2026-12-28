<script lang="ts">
	import { getConnection } from '#lib/connection.svelte.ts';
	import { dangersOf } from '#lib/room.ts';

	const connection = getConnection();
	const { live, status } = $derived(connection);

	const absent = $derived(
		live.offline.length > 1
			? 'Aucun réseau ne répond'
			: live.offline[0] === 'matter'
				? 'Le serveur Matter ne répond pas'
				: 'Zigbee2MQTT ne répond pas'
	);

	const notice = $derived(
		status === 'lost'
			? 'Connexion au serveur perdue. Nouvel essai en cours.'
			: status === 'open' && live.offline.length > 0
				? `${absent}. Les valeurs de ses appareils peuvent être anciennes.`
				: null
	);

	const dangers = $derived(dangersOf(live));
</script>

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
			<button type="button" onclick={() => (live.problem = null)}>Fermer</button>
		</p>
	{/if}
</div>

<style>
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

	button {
		min-height: var(--touch);
		border: 0;
		background: transparent;
		color: inherit;
		font-weight: var(--strong);
		text-decoration: underline;
	}

	button:focus-visible {
		outline-color: var(--on-panel);
	}
</style>
