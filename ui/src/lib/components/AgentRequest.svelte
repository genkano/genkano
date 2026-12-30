<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import {
		AlertDialog,
		AlertDialogBackdrop,
		AlertDialogContent,
		AlertDialogDescription,
		AlertDialogTitle
	} from '@ui-sdk/svelte/alert-dialog';
	import type { Assistant } from '#lib/agent.svelte.ts';

	let { assistant }: { assistant: Assistant } = $props();

	// Le texte reste lisible pendant que la fenêtre se ferme.
	let text = $state('');
	$effect(() => {
		if (assistant.request) text = assistant.request.text;
	});
</script>

<!-- L'agent ne voit pas cette fenêtre : il ne peut pas répondre à la place de la personne. -->
<AlertDialog
	bind:open={
		() => assistant.request !== undefined,
		(open) => {
			if (!open) assistant.answer(false);
		}
	}
>
	<AlertDialogBackdrop class="veil" data-agent-hidden />
	<AlertDialogContent class="request" data-agent-hidden>
		<AlertDialogTitle class="title">{t('Un assistant demande ton accord')}</AlertDialogTitle>
		<AlertDialogDescription>{text}</AlertDialogDescription>
		<!-- De vrais boutons : un composant de l'UI SDK pourrait être pressé par l'agent. -->
		<div>
			<button type="button" onclick={() => assistant.answer(false)}>{t('Refuser')}</button>
			<button type="button" class="main" onclick={() => assistant.answer(true)}>
				{t('Accepter')}
			</button>
		</div>
	</AlertDialogContent>
</AlertDialog>

<style>
	:global(.veil) {
		position: fixed;
		inset: 0;
		background: color-mix(in srgb, var(--shadow) 55%, transparent);
	}

	:global(.request) {
		position: fixed;
		inset: 0;
		display: grid;
		gap: var(--space-3);
		width: min(26rem, 100vw - var(--space-6));
		height: fit-content;
		margin: auto;
		padding: var(--space-5);
		border: 0;
		border-radius: var(--radius-large);
		background: var(--paper);
		color: var(--ink);
		box-shadow: var(--floating);
	}

	:global(.request .title) {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	div {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: var(--space-3);
		margin-top: var(--space-3);
	}

	button {
		min-height: calc(var(--touch) + var(--space-1));
		border: var(--hairline) solid var(--edge);
		border-radius: var(--radius);
		background: transparent;
		color: inherit;
		font-weight: var(--strong);
	}

	.main {
		border-color: var(--action);
		background: var(--action);
		color: var(--on-action);
	}
</style>
