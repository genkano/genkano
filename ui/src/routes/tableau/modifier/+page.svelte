<script lang="ts">
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import { canGrow, cardName, choicesOf, move, PERIODS } from '#lib/board.ts';
	import BoardGrid from '#lib/components/BoardGrid.svelte';
	import Button from '#lib/components/Button.svelte';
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

	const known = $derived({ home: connection.live.home, scenes, cards: connection.live.cards });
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
						<Button variant="outlined" disabled={selected === 0} onclick={() => shift(-1)}>
							Avant
						</Button>
						<Button
							variant="outlined"
							disabled={selected === draft.cards.length - 1}
							onclick={() => shift(1)}
						>
							Après
						</Button>
						{#if card.card === 'device' && canGrow(card, known)}
							<Button variant="outlined" onclick={() => (card.full = !card.full)}>
								{card.full ? 'Réduire' : 'Agrandir'}
							</Button>
						{/if}
						<Button variant="outlined" onclick={remove}>Retirer</Button>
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
		bottom: calc(var(--bar) + var(--space-3));
		display: grid;
		gap: var(--space-3);
		padding: var(--space-4);
		border-radius: var(--radius);
		background: var(--panel);
		color: var(--on-panel);
		box-shadow: var(--floating);
	}

	.actions {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(6rem, 1fr));
		gap: var(--space-2);
	}

	@media (min-width: 64rem) {
		.settings {
			bottom: var(--space-3);
		}
	}

	.settings :global(:focus-visible) {
		outline-color: var(--on-panel);
	}
</style>
