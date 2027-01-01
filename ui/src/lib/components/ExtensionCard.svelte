<script lang="ts">
	import { LOCALE, several, t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import { request } from '#lib/api.ts';
	import { logAddress } from '#lib/logs.ts';
	import { concerned, leaks, rightsOf, stateOf } from '#lib/extension.ts';
	import type { Entrusted, Extension, ExtensionCard, Offer, Snapshot } from '#lib/model.ts';
	import { getVersions } from '#lib/versions.svelte.ts';
	import AccountLink from './AccountLink.svelte';
	import Button from './Button.svelte';
	import Choice from './Choice.svelte';
	import ExtensionTile from './ExtensionTile.svelte';
	import Spinner from './Spinner.svelte';
	import Switch from './Switch.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { amount } from '#lib/format.ts';
	import { bound, sumOf } from '#lib/room.ts';
	import Link from './Link.svelte';

	interface Props {
		extension: Extension;
		home: Snapshot['home'];
		/** Les cartes de toutes les extensions. */
		cards: ExtensionCard[];
		/** La nouvelle version que propose le magasin. */
		update?: Offer;
		/** L'extension a changé : la liste est à relire. */
		onchange: () => Promise<void>;
	}

	let { extension, home, cards, update, onchange }: Props = $props();

	const versions = getVersions();
	const stage = $derived(versions.stageOf(extension.id));
	const waiting = $derived(extension.status === 'to_accept');
	const own = $derived(cards.filter((card) => card.extension === extension.id));
	const groups = $derived(rightsOf(extension));
	const devices = $derived(concerned(extension.permissions, home.devices));
	const given = $derived(extension.granted?.devices);

	const connection = getConnection();
	/** Ceux qu'elle apporte portent son nom devant le leur. */
	const brought = $derived(home.devices.filter(({ id }) => id.startsWith(`${extension.id}:`)));
	const sum = $derived(sumOf(connection.live, brought));
	const figures = $derived([
		{
			value: String(brought.length),
			label: several(brought.length) ? t('appareils') : t('appareil')
		},
		...(sum.heating === undefined
			? []
			: [{ value: String(sum.heating), label: t('en chauffe'), lit: sum.heating > 0 }]),
		...(sum.watts === undefined
			? []
			: [{ value: bound(amount('power', sum.watts)), label: t('en ce moment') }]),
		...(sum.missing > 0 ? [{ value: String(sum.missing), label: t('hors ligne') }] : [])
	]);

	/** Une extension livrée se lit dans la langue de l'écran, une autre comme son auteur l'écrit. */
	const shippedText = (text: string) => (extension.shipped ? said(text) : text);
	const name = $derived(shippedText(extension.name));

	/** `null` tant que la personne n'a rien ouvert ni fermé. */
	let opened = $state<boolean | null>(null);
	const open = $derived(opened ?? waiting);
	let removing = $state(false);
	let busy = $state(false);
	let problem = $state<string | null>(null);

	/** Le choix en cours, ou `undefined` pour garder l'accord donné. */
	let which = $state<'all' | 'only'>();
	let picked = $state<string[]>();
	const scope = $derived(which ?? (given && (given === 'all' ? 'all' : 'only')));
	const chosen = $derived(picked ?? (given && given !== 'all' ? given.only : []));

	const places = $derived.by(() => {
		const rooms = home.floors.flatMap(({ rooms }) => rooms);
		const byName = [...devices].sort((a, b) =>
			a.name.localeCompare(b.name, LOCALE, { numeric: true })
		);
		return [
			...rooms.map(({ id, name }) => ({
				name,
				devices: byName.filter(({ placement }) => placement?.room === id)
			})),
			{ name: t('Hors du plan'), devices: byName.filter(({ placement }) => !placement) }
		].filter(({ devices }) => devices.length > 0);
	});

	const entrusted = $derived.by((): Entrusted | undefined => {
		if (devices.length === 0 && !scope) return { only: [] };
		if (scope === 'only') return { only: chosen };
		return scope;
	});
	const incomplete = $derived(!entrusted || (scope === 'only' && chosen.length === 0));

	async function choose(devices: Entrusted, enabled: boolean) {
		if (busy) return;
		busy = true;
		const { id, permissions } = extension;
		problem = await request('PUT', `extensions/${id}`, { permissions, devices, enabled });
		await onchange();
		busy = false;
		if (problem) return;
		which = picked = undefined;
		opened = null;
	}

	/** Une extension livrée reste : seule la version du magasin est retirée. */
	async function remove() {
		busy = true;
		problem = await request('DELETE', `extensions/${extension.id}`);
		removing = false;
		await onchange();
		busy = false;
	}

	async function upgrade() {
		await versions.install([extension.id]);
		await onchange();
	}

	function pick(ids: string[], wanted: boolean) {
		const others = chosen.filter((known) => !ids.includes(known));
		picked = wanted ? [...others, ...ids] : others;
	}
</script>

<article class={{ waiting }}>
	<div class="head">
		<div>
			<h2>{name}</h2>
			<p class={{ fallen: extension.status === 'fallen' }}>
				{#if extension.status === 'starting'}<Spinner />{/if}
				{stateOf(extension)}
			</p>
		</div>
		{#if !waiting && given}
			<Switch
				label={t('Activer {name}', { name })}
				confirm={extension.permissions.provide && extension.enabled
					? t('Arrêter l’extension {name}. Ses appareils quittent la maison jusqu’à son retour.', {
							name
						})
					: t('Changer l’état de l’extension {name}.', { name })}
				checked={extension.enabled}
				disabled={busy ||
					extension.status === 'outdated' ||
					(extension.withdrawn && !extension.enabled)}
				onchange={(enabled) => choose(given, enabled)}
			/>
		{/if}
	</div>
	{#if extension.description}<p>{shippedText(extension.description)}</p>{/if}
	{#if extension.permissions.provide && ['stopped', 'outdated'].includes(extension.status)}
		<p>{t('Ses appareils ne sont plus dans la maison. Leur place sur le plan est gardée.')}</p>
	{/if}
	{#if extension.status === 'outdated'}
		<p>
			{update
				? t('Mets-la à jour pour la remettre en marche. Son accord et ses réglages sont gardés.')
				: t(
						'Aucune version qui convient n’est connue pour l’instant. Son accord et ses réglages sont gardés.'
					)}
		</p>
	{/if}
	{#if extension.withdrawn}
		<p class="leak">
			{update
				? t(
						'Le magasin a retiré cette version, qui est arrêtée. Une version plus récente la remplace.'
					)
				: t('Le magasin a retiré cette version, qui est arrêtée. Il vaut mieux la retirer aussi.')}
		</p>
	{/if}
	{#if problem}<p role="alert">{problem}</p>{/if}
	{#if versions.problems[extension.id]}<p role="alert">{versions.problems[extension.id]}</p>{/if}

	{#if update}
		<div class="update">
			<p>
				{t('Version {version} disponible, à la place de {installed}.', {
					version: update.version,
					installed: extension.version
				})}
			</p>
			{#if stage === 'waiting'}
				<span>{t('En attente')}</span>
			{:else}
				<Button
					aria-label={stage
						? t('Mise à jour de {name}', { name })
						: t('Mettre à jour {name}', { name })}
					confirm={t('Mettre à jour l’extension {name} depuis le magasin.', { name })}
					aria-busy={stage === 'running'}
					disabled={busy || versions.work !== undefined}
					onclick={upgrade}
				>
					{#if stage}<Spinner />{t('Mise à jour')}{:else}{t('Mettre à jour')}{/if}
				</Button>
			{/if}
		</div>
		{#if stage === 'running'}<p role="status">{versions.lastWord(extension.id)}</p>{/if}
	{/if}

	{#if brought.length > 0}
		<dl class="figures">
			{#each figures as { value, label, lit } (label)}
				<div class={{ lit }}>
					<dt>{label}</dt>
					<dd>{value}</dd>
				</div>
			{/each}
		</dl>
		<Link
			class="button filled"
			href="/appareils/#brought"
			aria-label={t('Voir les appareils, {name}', { name })}
		>
			{t('Voir les appareils')}
		</Link>
	{/if}

	{#if extension.account && extension.permissions.account && extension.enabled && !waiting}
		<AccountLink
			extension={extension.id}
			account={extension.permissions.account}
			state={extension.account}
			{onchange}
		/>
	{/if}

	{#if own.length > 0}
		<div class="cards">
			{#each own as card (card.id)}<ExtensionTile {card} inside />{/each}
		</div>
		<p class="version">{t('Ajoute ces cartes à un tableau pour les montrer à la maison.')}</p>
	{/if}

	{#if open}
		{#if groups.length > 0}
			<section aria-label={t('Permissions')}>
				{#each groups as { title, rights } (title)}
					<div>
						<h3>{title}</h3>
						<ul>
							{#each rights as { key, text, fresh, serious } (key)}
								<li class={{ serious }}>
									{text}{#if fresh}<span class="fresh">{t('nouveau')}</span>{/if}
								</li>
							{/each}
						</ul>
					</div>
				{/each}
			</section>
			{#if leaks(extension.permissions)}
				<p class="leak">{t('Ce qu’elle voit peut être envoyé à ces adresses.')}</p>
			{/if}
		{:else}
			<p>{t('Elle ne demande aucune permission.')}</p>
		{/if}

		{#if devices.length > 0}
			<Choice
				label={t('Sur quels appareils')}
				options={[
					{ value: 'all', name: t('Tous, même les futurs') },
					{ value: 'only', name: t('Ceux que je choisis') }
				]}
				value={scope}
				disabled={busy}
				onchange={(value) => (which = value)}
			/>
			{#if scope === 'only'}
				<div class="places">
					{#each places as { name, devices } (name)}
						{const count = $derived(devices.filter(({ id }) => chosen.includes(id)).length)}
						<details>
							<summary>
								{name}<span>
									{count > 0
										? t('{count} sur {length}', { count, length: devices.length })
										: t('aucun')}
								</span>
							</summary>
							<fieldset disabled={busy}>
								<legend class="hidden">{name}</legend>
								<label>
									<input
										type="checkbox"
										checked={count === devices.length}
										indeterminate={count > 0 && count < devices.length}
										onchange={(event) =>
											pick(
												devices.map(({ id }) => id),
												event.currentTarget.checked
											)}
									/>
									<strong>{t('Toute la pièce')}</strong>
								</label>
								{#each devices as { id, name } (id)}
									<label>
										<input
											type="checkbox"
											checked={chosen.includes(id)}
											onchange={(event) => pick([id], event.currentTarget.checked)}
										/>
										{name}
									</label>
								{/each}
							</fieldset>
						</details>
					{/each}
				</div>
			{/if}
		{/if}

		{#if removing}
			<p>
				{extension.replaced
					? t('Revenir à la version livrée de {name} ? Ses réglages sont gardés.', { name })
					: t('Retirer {name} ? Son accord sera oublié.', { name })}
			</p>
			<div class="buttons">
				<Button
					confirm={extension.replaced
						? t('Revenir à la version de l’extension {name} livrée avec Genkano.', { name })
						: t('Retirer l’extension {name}.', { name })}
					aria-busy={busy}
					onclick={remove}
				>
					{extension.replaced ? t('Revenir') : t('Retirer')}
				</Button>
				<Button variant="outlined" onclick={() => (removing = false)}>{t('Garder')}</Button>
			</div>
		{:else}
			<div class="buttons">
				{#if waiting}
					<Button
						confirm={t('Donner à l’extension {name} les permissions et les appareils choisis.', {
							name
						})}
						disabled={incomplete}
						aria-busy={busy}
						onclick={() => entrusted && choose(entrusted, true)}
					>
						{t('Accepter et démarrer')}
					</Button>
				{:else if which || picked}
					<Button
						confirm={t('Donner à l’extension {name} les permissions et les appareils choisis.', {
							name
						})}
						disabled={incomplete}
						aria-busy={busy}
						onclick={() => entrusted && choose(entrusted, extension.enabled)}
					>
						{t('Enregistrer')}
					</Button>
				{/if}
				{#if !extension.shipped || extension.replaced}
					<Button variant="outlined" onclick={() => (removing = true)}>
						{extension.replaced ? t('Revenir à la version livrée') : t('Retirer')}
					</Button>
				{/if}
				{#if !waiting}
					<Button
						variant="outlined"
						onclick={() => {
							opened = null;
							which = picked = undefined;
						}}
					>
						{t('Fermer')}
					</Button>
				{/if}
			</div>
		{/if}
		<p class="version">
			{t('Version {version}.', { version: extension.version })}
			{#if extension.replaced}
				{t('Livrée avec Genkano, puis mise à jour depuis le magasin.')}
			{:else if extension.shipped}
				{t('Livrée avec Genkano, elle se met à jour avec lui ou depuis le magasin.')}
			{:else if extension.author}
				{t(
					'Signée, empreinte de l’auteur : {author}. Les mises à jour d’un autre auteur sont refusées.',
					{ author: extension.author }
				)}
			{:else}
				{t('Sans signature : rien ne prouve qui l’a écrite, ni qui écrira ses mises à jour.')}
			{/if}
			{#if !waiting}
				<a href={logAddress(extension.id)} aria-label={t('Voir le journal de {name}', { name })}>
					{t('Voir le journal')}
				</a>
			{/if}
		</p>
	{:else}
		<div class="buttons">
			<Button
				variant="outlined"
				aria-label={t('Permissions et appareils, {name}', { name })}
				onclick={() => (opened = true)}
			>
				{t('Permissions et appareils')}
			</Button>
		</div>
	{/if}
</article>

<style>
	article {
		display: grid;
		gap: var(--space-4);
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
		overflow-wrap: anywhere;
	}

	.waiting {
		/* Le jour, un bouton principal a la couleur du panneau. */
		--action: var(--light);
		--on-action: var(--on-light);

		background: var(--panel);
		color: var(--on-panel);
	}

	.waiting :global(:focus-visible) {
		outline-color: var(--on-panel);
	}

	.head {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
	}

	h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.fallen,
	.leak,
	[role='alert'] {
		font-weight: var(--strong);
	}

	.update {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-3);
		font-weight: var(--strong);
	}

	.figures {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(6.5rem, 1fr));
		gap: var(--space-2);
		margin: 0;
	}

	.figures div {
		display: flex;
		flex-direction: column-reverse;
		justify-content: flex-end;
		gap: var(--space-1);
		padding: var(--space-3) var(--space-4);
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
	}

	.figures .lit {
		background: var(--light);
		color: var(--on-light);
	}

	dt {
		font-size: var(--text-s);
	}

	dd {
		margin: 0;
		font-size: var(--text-heading);
		font-weight: var(--strong);
		font-variant-numeric: tabular-nums;
		line-height: 1.1;
	}

	.cards {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr));
		gap: var(--space-3);
	}

	section {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
		gap: var(--space-4);
	}

	h3 {
		margin-bottom: var(--space-2);
		padding: 0;
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	ul {
		display: grid;
		gap: var(--space-1);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	.serious {
		font-weight: var(--strong);
		text-decoration: underline;
		text-underline-offset: 0.2em;
	}

	li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		column-gap: var(--space-2);
	}

	.fresh {
		padding-inline: var(--space-2);
		border-radius: var(--radius);
		background: var(--light);
		color: var(--on-light);
		font-size: var(--text-s);
		font-weight: var(--strong);
	}

	.places {
		display: grid;
		border-top: var(--hairline) solid currentColor;
	}

	details {
		border-bottom: var(--hairline) solid currentColor;
	}

	summary {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		min-height: calc(var(--touch) + var(--space-2));
		font-weight: var(--strong);
		cursor: pointer;
	}

	summary::-webkit-details-marker {
		display: none;
	}

	summary span {
		font-weight: var(--regular);
	}

	summary span::after {
		content: ' ▾';
	}

	details[open] summary span::after {
		content: ' ▴';
	}

	.hidden {
		position: absolute;
		overflow: hidden;
		width: 1px;
		height: 1px;
		clip-path: inset(50%);
	}

	fieldset {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 14rem), 1fr));
		min-width: 0;
		margin: 0;
		padding: 0 0 var(--space-3);
		border: 0;
	}

	label {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		min-height: var(--touch);
		cursor: pointer;
	}

	input {
		flex: none;
		width: 1.25rem;
		height: 1.25rem;
		margin: 0;
		accent-color: var(--light);
	}

	.buttons {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-3);
	}

	.version {
		font-size: var(--text-s);
	}
</style>
