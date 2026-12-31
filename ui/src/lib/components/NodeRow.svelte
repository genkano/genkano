<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import { concerns } from '#lib/health.ts';
	import type { Member } from '#lib/live.ts';
	import Button from './Button.svelte';
	import Field from './Field.svelte';
	import Form from './Form.svelte';
	import ScreenLinks from './ScreenLinks.svelte';

	interface Props {
		node: Member;
		/** L'appareil vient d'entrer dans le réseau. */
		fresh?: boolean;
		/** Il reste à le poser sur le plan. */
		unplaced?: boolean;
		disabled: boolean;
	}

	let { node, fresh = false, unplaced = false, disabled }: Props = $props();

	const PROGRESS = {
		joining: t('Reconnaissance en cours, garde l’appareil éveillé'),
		ready: '',
		failed: t('Reconnaissance échouée. Retire-le, puis recommence près du coordinateur.'),
		unsupported: t('Aucune fonction reconnue')
	};

	let mode = $state<'closed' | 'rename' | 'remove'>('closed');
	let name = $state('');
	let busy = $state(false);
	let problem = $state<string | null>(null);
	/** L'appareil n'a pas pu être retiré normalement. */
	let stuck = $state(false);

	const matter = $derived(node.source === 'matter');
	const esphome = $derived(node.source === 'esphome');
	const PATHS = { zigbee: 'network', matter: 'matter', esphome: 'esphome' };
	const path = $derived(`${PATHS[node.source]}/${encodeURIComponent(node.address)}`);
	/** La place qu'un appareil Matter garde pour son nom. */
	const longest = $derived(matter ? 32 : 100);
	const details = $derived(
		[
			node.product,
			matter && node.devices.length > 1
				? t('{length} appareils', { length: node.devices.length })
				: '',
			PROGRESS[node.progress],
			node.health.battery === null
				? ''
				: t('Pile {battery}\u00a0%', { battery: node.health.battery })
		]
			.filter(Boolean)
			.join(', ')
	);

	function choose(next: typeof mode) {
		mode = next;
		// Un nouvel appareil porte son adresse comme nom : autant partir d'un champ vide.
		name = node.name === node.address ? '' : node.name;
		problem = null;
		stuck = false;
	}

	async function rename() {
		const refused = await request('PUT', path, { name });
		if (!refused) mode = 'closed';
		return refused;
	}

	async function remove() {
		busy = true;
		problem = await request('DELETE', stuck ? `${path}?force=true` : path);
		busy = false;
		// Le serveur Matter oublie de lui-même un appareil qui ne répond pas.
		// Celui d'ESPHome est seulement oublié ici, qu'il réponde ou non.
		if (problem) stuck = node.source === 'zigbee';
		else mode = 'closed';
	}
</script>

<li class={{ fresh }}>
	<div class="summary">
		<div aria-live={fresh ? 'polite' : undefined}>
			<strong>{node.name}</strong>
			<p class={{ waiting: node.progress === 'joining' }}>{details}</p>
			{#each concerns(node) as concern (concern)}<p class="concern">{concern}</p>{/each}
			{#if unplaced && node.progress === 'ready'}<a href="/plan/">{t('Placer sur le plan')}</a>{/if}
		</div>
		{#if mode === 'closed'}
			<div class="actions">
				<!-- Un appareil ESPHome garde le nom écrit dans son programme. -->
				{#if !esphome}
					<Button
						variant="outlined"
						{disabled}
						aria-label={t('Renommer {name}', { name: node.name })}
						onclick={() => choose('rename')}
					>
						{t('Renommer')}
					</Button>
				{/if}
				<Button
					variant="outlined"
					{disabled}
					aria-label={t('Retirer {name}', { name: node.name })}
					onclick={() => choose('remove')}
				>
					{t('Retirer')}
				</Button>
			</div>
		{/if}
	</div>

	{#if node.calls?.length}<ScreenLinks {node} {path} {disabled} />{/if}

	{#if mode === 'rename'}
		<Form action={t('Enregistrer le nom')} onsubmit={rename}>
			<Field label={t('Nom')} autocomplete="off" maxlength={longest} bind:value={name} />
		</Form>
		<Button variant="outlined" onclick={() => choose('closed')}>{t('Annuler')}</Button>
	{:else if mode === 'remove'}
		<p role="alert">
			{#if stuck}
				{t(
					'{problem} Tu peux l’oublier quand même. S’il fonctionne encore, réinitialise-le ensuite, car il garde la clé du réseau.',
					{ problem: problem ?? '' }
				)}
			{:else if matter}
				{t(
					'{problem} {name} quittera la maison. Pour le reprendre, il faudra l’ajouter de nouveau avec un code.',
					{ problem: problem ?? '', name: node.name }
				)}
				{#if node.health.silent}
					{t('Comme il ne répond pas, il gardera ses anciens réglages : réinitialise-le ensuite.')}
				{/if}
			{:else if esphome}
				{t(
					'{problem} {name} quittera la maison, avec sa clé et ce que son écran commande. Pour le reprendre, il faudra l’ajouter de nouveau.',
					{ problem: problem ?? '', name: node.name }
				)}
			{:else}
				{t('{name} quittera le réseau Zigbee. Pour le reprendre, il faudra l’ajouter de nouveau.', {
					name: node.name
				})}
			{/if}
		</p>
		<div class="actions">
			<Button
				confirm={t('Retirer {name} de la maison.', { name: node.name })}
				aria-busy={busy}
				disabled={disabled || busy}
				onclick={remove}
			>
				{busy ? t('Retrait en cours') : stuck ? t('Oublier l’appareil') : t('Retirer l’appareil')}
			</Button>
			<Button variant="outlined" disabled={busy} onclick={() => choose('closed')}>
				{t('Garder')}
			</Button>
		</div>
	{/if}
</li>

<style>
	li {
		display: grid;
		gap: var(--space-3);
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	.fresh {
		background: var(--light);
		color: var(--on-light);
	}

	.summary {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-3) var(--space-4);
	}

	.summary > div:first-child {
		flex: 1 1 12rem;
		min-width: 0;
		overflow-wrap: anywhere;
	}

	p {
		font-size: var(--text-s);
	}

	.concern {
		font-weight: var(--strong);
	}

	.waiting {
		animation: waiting var(--waiting) var(--ease) infinite alternate;
	}

	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}
</style>
