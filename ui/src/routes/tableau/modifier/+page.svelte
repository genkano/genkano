<script lang="ts">
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import { canGrow, cardName, choicesOf, move, PERIODS } from '#lib/board.ts';
	import BoardGrid from '#lib/components/BoardGrid.svelte';
	import Choice from '#lib/components/Choice.svelte';
	import Switch from '#lib/components/Switch.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import AddPart from '#lib/editor/AddPart.svelte';
	import EditorPage from '#lib/editor/EditorPage.svelte';
	import type { Board, Numbered, Scene } from '#lib/model.ts';

	const connection = getConnection();
	const id = $derived(browser ? Number(page.url.searchParams.get('id')) || null : null);

	let draft = $state<Board>();
	let scenes = $state.raw<Numbered<Scene>[]>([]);
	let selected = $state<number>();
	let problem = $state('');

	const known = $derived({ home: connection.live.home, scenes });
	const card = $derived(selected === undefined ? undefined : draft?.cards[selected]);

	// Une reconnexion ne doit pas effacer le tableau en cours.
	$effect(() => {
		if (connection.status === 'open' && !draft) void load();
	});

	async function load() {
		try {
			const [boards, all] = await Promise.all([
				read<Numbered<Board>[]>('boards'),
				read<Numbered<Scene>[]>('scenes')
			]);
			scenes = all;
			if (!id) {
				// Sans compte, chaque tableau est à toute la maison.
				draft = { name: '', shared: !connection.account, cards: [] };
				return;
			}
			const found = boards.find((board) => board.id === id);
			if (!found) {
				problem = 'Ce tableau n’existe plus.';
				return;
			}
			const { name, shared, cards } = found;
			draft = { name, shared, cards };
		} catch {
			problem = 'Le tableau n’a pas pu être lu.';
		}
	}

	function shift(step: number) {
		if (!draft || selected === undefined) return;
		move(draft.cards, selected, selected + step);
		selected += step;
	}

	function remove() {
		if (!draft || selected === undefined) return;
		draft.cards.splice(selected, 1);
		selected = undefined;
	}
</script>

<svelte:head><title>{draft?.name || 'Tableau'} · Rusty Home</title></svelte:head>

<main>
	{#if draft}
		<EditorPage
			title={id ? 'Modifier le tableau' : 'Nouveau tableau'}
			path="boards"
			{id}
			back={{ href: '/', label: 'Retour à la maison' }}
			bind:draft
		>
			{#if connection.account && connection.admin}
				<div class="line">
					<p>Montrer à toute la maison</p>
					<Switch
						label="Montrer à toute la maison"
						checked={draft.shared}
						onchange={(shared) => {
							if (draft) draft.shared = shared;
						}}
					/>
				</div>
			{/if}

			<section aria-label="Cartes">
				{#if draft.cards.length > 0}
					<p>Touche une carte pour la régler, puis fais-la glisser pour la déplacer.</p>
					<BoardGrid bind:cards={draft.cards} {known} editing bind:selected />
				{:else}
					<p>Choisis une première carte à montrer.</p>
				{/if}
				<div class="tools">
					{#each choicesOf(known) as { label, choices } (label)}
						<AddPart
							{label}
							kinds={choices.map(({ name }, index) => [String(index), name])}
							onadd={(index) => {
								if (!draft) return;
								draft.cards.push(structuredClone(choices[Number(index)].card));
								selected = draft.cards.length - 1;
							}}
						/>
					{/each}
				</div>
			</section>

			{#if card && selected !== undefined}
				<div class="settings" role="group" aria-label="Carte choisie">
					<strong>{cardName(card, known) ?? 'Introuvable'}</strong>
					{#if card.card === 'curve'}
						<Choice
							label="Durée"
							options={PERIODS}
							value={card.period}
							onchange={(period) => (card.period = period)}
						/>
					{/if}
					<div class="actions">
						<button type="button" disabled={selected === 0} onclick={() => shift(-1)}>Avant</button>
						<button
							type="button"
							disabled={selected === draft.cards.length - 1}
							onclick={() => shift(1)}
						>
							Après
						</button>
						{#if card.card === 'device' && canGrow(card, known)}
							<button type="button" onclick={() => (card.full = !card.full)}>
								{card.full ? 'Réduire' : 'Agrandir'}
							</button>
						{/if}
						<button type="button" onclick={remove}>Retirer</button>
					</div>
				</div>
			{/if}
		</EditorPage>
	{:else if problem}
		<p role="alert">{problem} <a href="/">Retour à la maison</a></p>
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-5);
		max-width: 64rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	.line {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		max-width: 24rem;
	}

	section {
		display: grid;
		gap: var(--space-4);
		min-width: 0;
	}

	.tools {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	/* Reste à portée du pouce, même sur un long tableau. */
	.settings {
		z-index: 3;
		position: sticky;
		bottom: var(--space-3);
		display: grid;
		gap: var(--space-3);
		padding: var(--space-4);
		/* Se détache des cartes sombres qui défilent dessous. */
		border: var(--line) solid var(--light);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
	}

	.actions {
		display: grid;
		grid-auto-columns: auto;
		grid-auto-flow: column;
		gap: var(--space-2);
	}

	button {
		min-height: var(--touch);
		padding: 0;
		border: var(--line) solid var(--on-panel-quiet);
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		font-size: var(--text-s);
		font-weight: var(--strong);
	}

	button:disabled {
		opacity: 0.55;
		cursor: default;
	}

	.settings :global(:focus-visible) {
		outline-color: var(--on-panel);
	}
</style>
