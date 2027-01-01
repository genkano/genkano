<script lang="ts">
	import { tick } from 'svelte';
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Choice from '#lib/components/Choice.svelte';
	import Field from '#lib/components/Field.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Picker from '#lib/components/Picker.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { LOCALE, several, t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import { asText, byDay, continued, lastMoment, matching, second } from '#lib/logs.ts';
	import type { Extension, LogLine } from '#lib/model.ts';

	/** Entre deux lectures, tant que la page est visible. */
	const PACE = 4000;
	/** Dans la liste, le choix de ne pas choisir d'extension. */
	const ALL = '*';

	const LEVELS: Partial<Record<LogLine['level'], string>> = {
		warning: t('Avertissement'),
		error: t('Erreur')
	};

	const connection = getConnection();
	const { admin } = $derived(connection);

	let extensions = $state.raw<Extension[]>([]);
	let lines = $state.raw<LogLine[]>();
	let unread = $state(false);

	/** Une extension, ou rien pour tout montrer. */
	let chosen = $state<string>();
	let level = $state<'all' | 'problems'>('all');
	let search = $state('');
	let copied = $state<'done' | 'refused'>();

	const asked = $derived(browser ? page.url.searchParams.get('extension') : null);
	const extension = $derived(chosen ?? asked ?? '');

	const nameOf = (id: string) => {
		const known = extensions.find((extension) => extension.id === id);
		return known ? (known.shipped ? said(known.name) : known.name) : id;
	};
	const options = $derived([
		{ value: ALL, label: t('Genkano et ses extensions') },
		...extensions
			.map(({ id }) => ({ value: id, label: nameOf(id), group: t('Extensions') }))
			.sort((a, b) => a.label.localeCompare(b.label, LOCALE))
	]);

	const shown = $derived(
		matching(lines ?? [], { extension, problems: level === 'problems', search })
	);
	const days = $derived(byDay(shown));

	$effect(() => {
		if (!admin) return;
		read<Extension[]>('extensions').then(
			(known) => (extensions = known),
			// Le journal de Genkano se lit aussi sans cette liste.
			() => {}
		);
	});

	$effect(() => {
		if (!admin) return;
		let left = false;
		let busy = false;
		let known: LogLine[] = [];

		async function load() {
			if (busy || document.hidden) return;
			busy = true;
			try {
				const since = lastMoment(known);
				const next = await read<LogLine[]>(`logs?since=${since}`);
				if (left) return;
				known = continued(known, since, next);
				lines = known;
				unread = false;
			} catch {
				if (!left) unread = true;
			} finally {
				busy = false;
			}
		}

		void load();
		const timer = setInterval(load, PACE);
		document.addEventListener('visibilitychange', load);
		return () => {
			left = true;
			clearInterval(timer);
			document.removeEventListener('visibilitychange', load);
		};
	});

	let list = $state<HTMLElement>();
	/** La liste suit les nouveaux messages, sauf si la personne est remontée. */
	let following = $state(true);

	function toEnd() {
		following = true;
		list?.scrollTo({ top: list.scrollHeight });
	}

	$effect(() => {
		void shown;
		// La liste peut n'apparaître qu'après ses messages.
		if (list && following) void tick().then(toEnd);
	});

	function choose(next: string) {
		chosen = next === ALL ? '' : next;
		following = true;
		copied = undefined;
	}

	async function copy() {
		try {
			await navigator.clipboard.writeText(asText(shown));
			copied = 'done';
		} catch {
			copied = 'refused';
		}
	}
</script>

<svelte:head><title>{t('Journaux')} · Genkano</title></svelte:head>

<main>
	<PageHeader title={t('Journaux')} />
	<Notices />

	{#if connection.status === 'connecting'}
		<p>{t('Connexion à la maison')}</p>
	{:else if !admin}
		<p>{t('Seul un administrateur peut lire les journaux.')}</p>
	{:else}
		<div class="filters">
			<Picker label={t('Journal')} value={extension || ALL} {options} onchange={choose} />
			<Choice
				quiet
				label={t('Messages à montrer')}
				options={[
					{ value: 'all', name: t('Tous') },
					{ value: 'problems', name: t('Problèmes') }
				]}
				value={level}
				onchange={(next) => (level = next)}
			/>
			<div class="search">
				<Field
					label={t('Chercher dans le journal')}
					type="search"
					required={false}
					autocomplete="off"
					bind:value={search}
				/>
			</div>
		</div>

		{#if unread}
			<p role="alert">
				{t('Ce journal n’a pas pu être lu. Nouvel essai dans quelques secondes.')}
			</p>
		{/if}
		<p class="note">{t('Messages de Genkano et de ses extensions depuis son démarrage.')}</p>

		{#if lines && shown.length === 0}
			<p>
				{lines.length === 0
					? t('Aucun message pour l’instant.')
					: t('Aucun message ne correspond.')}
			</p>
		{:else if lines}
			<!-- Défile au clavier. Une lecture à voix haute de chaque nouveau message serait sans fin. -->
			<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
			<div
				class="log"
				role="log"
				aria-live="off"
				aria-label={t('Journal')}
				tabindex="0"
				bind:this={list}
				onscroll={({ currentTarget: { scrollTop, scrollHeight, clientHeight } }) =>
					(following = scrollHeight - scrollTop - clientHeight < 24)}
			>
				{#each days as { day, lines }, index (index)}
					<h2>{day}</h2>
					<ol>
						{#each lines as line, index (index)}
							<li>
								<time datetime={new Date(line.at_ms).toISOString()}>{second(line.at_ms)}</time>
								<span class="text">
									{#if LEVELS[line.level]}
										<strong class={['level', line.level]}>{LEVELS[line.level]}</strong>
									{/if}
									{#if line.extension && !extension}
										<strong>{nameOf(line.extension)}</strong>
									{/if}
									{line.text}
								</span>
							</li>
						{/each}
					</ol>
				{/each}
			</div>
			<div class="gestures">
				<Button variant="outlined" onclick={copy}>{t('Copier ces messages')}</Button>
				{#if !following}
					<Button variant="plain" onclick={toEnd}>{t('Derniers messages')}</Button>
				{/if}
				<p role="status">
					{#if copied === 'done'}
						{t('Messages copiés')}
					{:else if copied === 'refused'}
						{t('La copie a été refusée par le navigateur.')}
					{:else}
						{several(shown.length)
							? t('{count} messages', { count: shown.length })
							: t('{count} message', { count: shown.length })}
					{/if}
				</p>
			</div>
		{/if}
	{/if}
</main>

<style>
	main {
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		gap: var(--space-4);
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}

	.filters {
		display: flex;
		flex-wrap: wrap;
		align-items: end;
		gap: var(--space-3);
	}

	.search {
		flex: 1 1 14rem;
	}

	.note,
	.gestures p {
		font-size: var(--text-s);
	}

	.log {
		max-height: 65dvh;
		padding: 0 var(--space-4) var(--space-4);
		border-radius: var(--radius-large);
		overflow-y: auto;
		overscroll-behavior: contain;
		background: var(--paper);
		box-shadow: var(--raised);
		font-size: var(--text-s);
	}

	h2 {
		position: sticky;
		top: 0;
		margin: 0;
		padding: var(--space-3) 0 var(--space-2);
		background: var(--paper);
		font-size: var(--text-s);
		font-weight: var(--strong);
	}

	h2::first-letter {
		text-transform: uppercase;
	}

	/* Les heures n'ont pas toutes la même largeur : la liste aligne les messages. */
	ol {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr);
		column-gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: grid;
		grid-column: 1 / -1;
		grid-template-columns: subgrid;
		padding: var(--space-1) 0;
		border-top: var(--hairline) solid var(--edge);
	}

	time {
		font-variant-numeric: tabular-nums;
	}

	.text {
		overflow-wrap: anywhere;
	}

	.level {
		padding: 0 var(--space-2);
		border-radius: var(--space-2);
		background: var(--light);
		color: var(--on-light);
	}

	.level.error {
		background: var(--alarm);
		color: var(--on-alarm);
	}

	.gestures {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2) var(--space-3);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
