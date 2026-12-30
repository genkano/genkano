<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { tick } from 'svelte';
	import { flip } from 'svelte/animate';
	import { cardName, isBroad, isWide, move, type Known } from '#lib/board.ts';
	import type { Card } from '#lib/model.ts';
	import CardView from './CardView.svelte';

	interface Props {
		cards: Card[];
		known: Known;
		/** Les cartes se choisissent et se déplacent au lieu d'agir. */
		editing?: boolean;
		/** La carte choisie, pendant la modification. */
		selected?: number;
	}

	let { cards = $bindable(), known, editing = false, selected = $bindable() }: Props = $props();

	let list = $state<HTMLUListElement>();
	let dragging = $state(false);
	/** La carte qui vient de céder sa place : elle n'est pas reprise tant que le doigt y reste. */
	let passed: Card | undefined;

	const still = matchMedia('(prefers-reduced-motion: reduce)').matches;

	// La carte choisie reste visible au-dessus de ses réglages.
	$effect(() => {
		if (selected === undefined || dragging) return;
		list?.children[selected]?.scrollIntoView({
			block: 'nearest',
			behavior: still ? 'auto' : 'smooth'
		});
	});

	function shift(to: number) {
		if (selected === undefined || to < 0 || to >= cards.length) return;
		move(cards, selected, to);
		selected = to;
	}

	function drag(event: PointerEvent) {
		if (!dragging || selected === undefined) return;
		const under = document.elementFromPoint(event.clientX, event.clientY)?.closest('li');
		const to = under && list ? [...list.children].indexOf(under) : -1;
		const card = cards[to];
		if (to < 0 || to === selected) passed = undefined;
		else if (card !== passed) {
			passed = card;
			shift(to);
		}
	}

	async function press(event: KeyboardEvent) {
		const step = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[event.key];
		if (!step || selected === undefined) return;
		event.preventDefault();
		shift(selected + step);
		// Une carte déplacée perd le clavier : il la suit.
		await tick();
		list?.children[selected]?.querySelector<HTMLButtonElement>('.handle')?.focus();
	}
</script>

<svelte:window
	onpointermove={drag}
	onpointerup={() => (dragging = false)}
	onpointercancel={() => (dragging = false)}
/>

<ul bind:this={list} class={{ editing }}>
	{#each cards as card, index (card)}
		<li
			class={{ wide: isWide(card), broad: isBroad(card), selected: editing && index === selected }}
			animate:flip={{ duration: still || !editing ? 0 : 200 }}
		>
			<div class="content" inert={editing}><CardView {card} {known} /></div>
			{#if editing}
				<button
					type="button"
					class="handle"
					aria-pressed={index === selected}
					aria-label={t('{value}, carte {value2} sur {length}', {
						value: cardName(card, known) ?? t('Carte introuvable'),
						value2: index + 1,
						length: cards.length
					})}
					onfocus={() => {
						if (!dragging) selected = index;
					}}
					onclick={() => (selected = index)}
					onkeydown={press}
					onpointerdown={(event) => {
						// Au doigt, un premier appui choisit la carte et laisse défiler la page.
						if (event.button !== 0 || (event.pointerType !== 'mouse' && index !== selected)) return;
						selected = index;
						passed = undefined;
						dragging = true;
						// Sans cela, le navigateur garde le doigt attaché à un élément qui change de place.
						if (event.currentTarget.hasPointerCapture(event.pointerId)) {
							event.currentTarget.releasePointerCapture(event.pointerId);
						}
					}}
				></button>
			{/if}
		</li>
	{/each}
</ul>

<style>
	ul {
		display: grid;
		/* Au moins deux colonnes, pour qu'une carte large tienne toujours. */
		grid-template-columns: repeat(auto-fill, minmax(min(10rem, 45%), 1fr));
		grid-auto-rows: minmax(var(--tile), auto);
		gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li {
		position: relative;
		min-width: 0;
	}

	.editing li {
		scroll-margin-block: var(--space-5) calc(var(--tile) + var(--space-6));
	}

	.wide {
		grid-row: span 2;
		grid-column: span 2;
	}

	.broad {
		grid-column: span 2;
	}

	.content {
		height: 100%;
	}

	.handle {
		z-index: 2;
		position: absolute;
		inset: 0;
		width: 100%;
		border: 0;
		border-radius: var(--radius);
		background: transparent;
		cursor: grab;
	}

	.selected .handle {
		outline: var(--line) solid var(--ink);
		outline-offset: 3px;
		/* Le doigt déplace la carte choisie sans faire défiler la page. */
		touch-action: none;
	}

	.handle:active {
		cursor: grabbing;
	}

	.editing {
		user-select: none;
	}
</style>
