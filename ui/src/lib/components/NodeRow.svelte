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
		/** Les écrans ne le montrent pas. */
		hidden?: boolean;
		disabled: boolean;
	}

	let { node, fresh = false, unplaced = false, hidden = false, disabled }: Props = $props();

	const PROGRESS = $derived({
		joining: t('Reconnaissance en cours, garde l’appareil éveillé'),
		needs_code: node.consent
			? t('Attend ton accord sur son écran')
			: t('Attend le code affiché sur son écran'),
		ready: '',
		failed: t('Reconnaissance échouée. Retire-le, puis recommence près du coordinateur.'),
		unsupported: t('Aucune fonction reconnue')
	});

	let mode = $state<'closed' | 'rename' | 'remove'>('closed');
	let name = $state('');
	let busy = $state(false);
	let problem = $state<string | null>(null);
	/** L'appareil n'a pas pu être retiré normalement. */
	let stuck = $state(false);

	const matter = $derived(node.source === 'matter');
	const esphome = $derived(node.source === 'esphome');
	/** Relié par une extension du magasin, donc oublié et non réinitialisé. */
	const linked = $derived(node.source === 'linked');
	const PATHS = { zigbee: 'network', matter: 'matter', esphome: 'esphome', linked: '' };
	const path = $derived.by(() => {
		const root = linked ? `extensions/${node.extension}/peers` : PATHS[node.source];
		return `${root}/${encodeURIComponent(node.address)}`;
	});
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
				: t('Pile {battery}\u00a0%', { battery: node.health.battery }),
			hidden ? t('Masqué') : ''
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

	let code = $state('');
	let asking = $state(false);

	async function pair() {
		const refused = await request('PUT', `${path}/code`, { code });
		code = '';
		return refused;
	}

	/** L'appareil affiche un nouveau code, ou une nouvelle demande : l'ancien ne sert plus. */
	async function askCode() {
		asking = true;
		problem = await request('PUT', `${path}/code`, { code: null });
		asking = false;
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
				<!-- Le nom d'un appareil ESPHome est dans son programme, un autre se choisit à l'ajout. -->
				{#if !esphome && !linked}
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

	{#if node.progress === 'needs_code' && node.consent && mode === 'closed'}
		<div class="code">
			<p>
				{t(
					'Allume-le et choisis Autoriser sur son écran, avec sa télécommande. La demande y reste peu de temps.'
				)}
			</p>
			{#if problem}<p role="alert">{problem}</p>{/if}
			<div>
				<Button
					variant="outlined"
					aria-label={t('Redemander l’accord à {name}', { name: node.name })}
					aria-busy={asking}
					disabled={disabled || asking}
					onclick={askCode}
				>
					{t('Redemander l’accord')}
				</Button>
			</div>
		</div>
	{:else if node.progress === 'needs_code' && mode === 'closed'}
		<div class="code" data-agent-hidden>
			<Form action={t('Relier')} onsubmit={pair}>
				<Field
					label={t('Code affiché sur {name}', { name: node.name })}
					hint={t('Allume-le s’il n’affiche rien, puis demande un nouveau code.')}
					autocomplete="off"
					autocapitalize="characters"
					spellcheck="false"
					maxlength={20}
					bind:value={code}
				/>
			</Form>
			{#if problem}<p role="alert">{problem}</p>{/if}
			<div>
				<Button
					variant="outlined"
					aria-busy={asking}
					disabled={disabled || asking}
					onclick={askCode}
				>
					{t('Afficher un nouveau code')}
				</Button>
			</div>
		</div>
	{/if}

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
			{:else if linked}
				{t(
					'{problem} {name} quittera la maison. Pour le reprendre, il faudra l’ajouter de nouveau.',
					{
						problem: problem ?? '',
						name: node.name
					}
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

	.code {
		display: grid;
		gap: var(--space-3);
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
