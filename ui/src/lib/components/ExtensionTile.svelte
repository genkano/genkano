<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import type { ExtensionCard } from '#lib/model.ts';
	import Button from './Button.svelte';

	interface Props {
		card: ExtensionCard;
		/** Posée dans la fiche de son extension, qui porte déjà le relief et le nom. */
		inside?: boolean;
	}

	let { card, inside = false }: Props = $props();

	let pressed = $state<string>();
	let problem = $state<string | null>(null);

	async function press(button: string) {
		if (pressed) return;
		pressed = button;
		problem = await request('POST', `extensions/${card.extension}/cards/${card.id}/${button}`);
		pressed = undefined;
	}
</script>

<section class={{ inside }} aria-label="{card.title}, {card.name}">
	<div>
		<h3>{card.title}</h3>
		{#if !inside}<p>{card.name}</p>{/if}
	</div>
	{#if card.lines.length > 0}
		<dl>
			{#each card.lines as { label, value, important }, index (index)}
				<div class={{ important }}>
					<dt>{label}</dt>
					<dd>{value}</dd>
				</div>
			{/each}
		</dl>
	{/if}
	{#if problem}<p role="alert">{problem}</p>{/if}
	{#if card.buttons.length > 0}
		<div class="buttons">
			{#each card.buttons as { id, label } (id)}
				<Button
					variant="outlined"
					aria-label="{label}, {card.title}, {card.name}"
					confirm={t('Appuyer sur « {label} » dans la carte « {title} » de l’extension {name}.', {
						label,
						title: card.title,
						name: card.name
					})}
					aria-busy={pressed === id}
					onclick={() => press(id)}
				>
					{label}
				</Button>
			{/each}
		</div>
	{/if}
</section>

<style>
	section {
		display: flex;
		flex-direction: column;
		gap: var(--space-3);
		height: 100%;
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		color: var(--ink);
		box-shadow: var(--raised);
		overflow-wrap: anywhere;
	}

	.inside {
		border: var(--hairline) solid var(--edge);
		border-radius: var(--radius);
		box-shadow: none;
	}

	h3 {
		margin: 0;
		padding: 0;
		font-size: var(--text-m);
		font-weight: var(--strong);
		line-height: 1.2;
	}

	h3 + p {
		margin-top: var(--space-1);
		font-size: var(--text-s);
	}

	dl {
		display: grid;
		gap: var(--space-2);
		margin: 0;
		font-size: var(--text-s);
	}

	dl div {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		column-gap: var(--space-4);
	}

	dd {
		margin: 0;
		font-weight: var(--strong);
	}

	.important {
		padding: var(--space-1) var(--space-2);
		border-radius: var(--space-2);
		background: var(--light);
		color: var(--on-light);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}

	.buttons {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
		margin-top: auto;
	}
</style>
