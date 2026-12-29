<script lang="ts">
	import type { Snippet } from 'svelte';
	import { beforeNavigate, goto } from '$app/navigation';
	import { request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Field from '#lib/components/Field.svelte';
	import Form from '#lib/components/Form.svelte';
	import Icon from '#lib/components/Icon.svelte';

	interface Props {
		title: string;
		/** `automations`, `scenes` ou `boards`. */
		path: string;
		/** Le numéro de l'élément enregistré, ou `null` pour un nouveau. */
		id: number | null;
		draft: { name: string };
		/** La page qui mène ici, et son nom pour un lecteur d'écran. */
		back?: { href: string; label: string };
		children: Snippet;
	}

	let {
		title,
		path,
		id,
		draft = $bindable(),
		back = { href: '/automatisations/', label: 'Retour aux automatisations' },
		children
	}: Props = $props();

	const written = () => JSON.stringify(draft);
	const before = written();

	let leaving = false;
	let removing = $state(false);
	let problem = $state<string | null>(null);

	beforeNavigate((navigation) => {
		if (leaving || written() === before) return;
		if (navigation.willUnload || !confirm('Quitter sans enregistrer ?')) navigation.cancel();
	});

	async function leave() {
		leaving = true;
		await goto(back.href);
	}

	async function save() {
		const refused = id
			? await request('PUT', `${path}/${id}`, draft)
			: await request('POST', path, draft);
		if (!refused) await leave();
		return refused;
	}

	async function remove() {
		removing = false;
		problem = await request('DELETE', `${path}/${id}`);
		if (!problem) await leave();
	}
</script>

<header>
	<a href={back.href} aria-label={back.label}><Icon name="back" /></a>
	<h1>{title}</h1>
</header>

<Form action="Enregistrer" onsubmit={save}>
	<Field label="Nom" autocomplete="off" maxlength={100} bind:value={draft.name} />
	{@render children()}
</Form>

{#if id}
	<div class="remove">
		{#if problem}<p role="alert">{problem}</p>{/if}
		{#if removing}
			<Button onclick={remove}>Supprimer pour toujours</Button>
			<Button variant="outlined" onclick={() => (removing = false)}>Garder</Button>
		{:else}
			<Button variant="outlined" onclick={() => (removing = true)}>Supprimer</Button>
		{/if}
	</div>
{/if}

<style>
	header {
		display: flex;
		align-items: center;
		gap: var(--space-3);
	}

	header a {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-3));
		place-items: center;
	}

	.remove {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-2);
	}

	[role='alert'] {
		flex: 1 1 100%;
		font-weight: var(--strong);
	}
</style>
