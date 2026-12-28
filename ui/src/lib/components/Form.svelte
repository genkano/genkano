<script lang="ts">
	import type { Snippet } from 'svelte';
	import Button from './Button.svelte';

	interface Props {
		action: string;
		/** Rend le problème à montrer, ou `null`. */
		onsubmit: () => Promise<string | null>;
		children: Snippet;
	}

	let { action, onsubmit, children }: Props = $props();

	let busy = $state(false);
	let problem = $state<string | null>(null);

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		if (busy) return;
		busy = true;
		problem = null;
		problem = await onsubmit();
		busy = false;
	}
</script>

<form onsubmit={submit}>
	{@render children()}
	<p role="alert">{problem}</p>
	<Button type="submit" aria-busy={busy}>{action}</Button>
</form>

<style>
	form {
		display: grid;
		gap: var(--space-4);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}

	[role='alert']:empty {
		display: none;
	}
</style>
