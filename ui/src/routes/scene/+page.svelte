<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import { newOrder, ordersOf, unlocking } from '#lib/automation.ts';
	import Button from '#lib/components/Button.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import AddPart from '#lib/editor/AddPart.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import EditorPage from '#lib/editor/EditorPage.svelte';
	import OrderPart from '#lib/editor/OrderPart.svelte';
	import Parts from '#lib/editor/Parts.svelte';
	import type { Numbered, Scene } from '#lib/model.ts';

	const connection = getConnection();
	const { live } = $derived(connection);
	const id = $derived(browser ? Number(page.url.searchParams.get('id')) || null : null);

	let draft = $state<Scene>();
	let problem = $state('');

	const rooms = $derived(
		live.home.floors
			.flatMap((floor) => floor.rooms)
			.filter((room) => ordersOf(live, room.id).length > 0)
	);

	$effect(() => {
		if (connection.status === 'open' && !draft) void load();
	});

	async function load() {
		if (!id) {
			draft = { name: '', commands: [] };
			return;
		}
		try {
			const found = (await read<Numbered<Scene>[]>('scenes')).find((scene) => scene.id === id);
			if (!found) {
				problem = t('Cette scène n’existe plus.');
				return;
			}
			draft = { name: found.name, commands: found.commands };
		} catch {
			problem = t('La scène n’a pas pu être lue.');
		}
	}

	/** Remplace les réglages des appareils de la pièce par leur état actuel. */
	function copy(room: string) {
		if (!draft) return;
		const orders = ordersOf(live, room);
		const copied = new Set(orders.map(({ device }) => device));
		const others = draft.commands.filter(({ device }) => device && !copied.has(device));
		draft.commands = [...others, ...orders];
	}
</script>

<svelte:head><title>{draft?.name || t('Scène')} · Rusty Home</title></svelte:head>

<main>
	{#if draft}
		<EditorPage
			title={id ? t('Modifier la scène') : t('Nouvelle scène')}
			path="scenes"
			{id}
			consent={unlocking(draft)?.replace(t('Appliquer'), t('Enregistrer'))}
			bind:draft
		>
			<section>
				<h2>{t('Réglages')}</h2>
				{#if draft.commands.length > 0}
					<Parts bind:parts={draft.commands} link={t('et')}>
						{#snippet part(index)}
							{#if draft}
								<OrderPart
									order={draft.commands[index]}
									onchange={(order) => {
										if (draft) draft.commands[index] = order;
									}}
								/>
							{/if}
						{/snippet}
					</Parts>
				{:else}
					<p>{t('Règle une pièce comme tu l’aimes, puis copie-la ici.')}</p>
				{/if}
				<div class="tools">
					<AddPart
						label={t('Copier une pièce')}
						kinds={rooms.map(({ id, name }) => [id, name])}
						onadd={copy}
					/>
					<Button variant="outlined" onclick={() => draft?.commands.push(newOrder())}>
						{t('Ajouter un réglage')}
					</Button>
				</div>
			</section>
		</EditorPage>
	{:else if problem}
		<PageHeader title={t('Scène')} />
		<p role="alert">{problem} <a href="/automatisations/">{t('Retour aux automatisations')}</a></p>
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-5);
		max-width: 44rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	section {
		display: grid;
		gap: var(--space-3);
		min-width: 0;
		padding-top: var(--space-4);
		border-top: var(--hairline) solid var(--edge);
		font-size: var(--text-l);
	}

	h2 {
		font-size: var(--text-heading);
		font-weight: var(--strong);
		line-height: 1.1;
	}

	p {
		font-size: var(--text-m);
	}

	.tools {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2);
		font-size: var(--text-m);
	}
</style>
