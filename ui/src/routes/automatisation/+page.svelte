<script lang="ts">
	import { browser } from '$app/env';
	import { page } from '$app/state';
	import { read } from '#lib/api.ts';
	import {
		CONDITION_KINDS,
		MODE_NAMES,
		newAutomation,
		newCondition,
		newMode,
		newTrigger,
		TRIGGER_KINDS
	} from '#lib/automation.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import ActionParts from '#lib/editor/ActionParts.svelte';
	import AddPart from '#lib/editor/AddPart.svelte';
	import ConditionPart from '#lib/editor/ConditionPart.svelte';
	import EditorPage from '#lib/editor/EditorPage.svelte';
	import NumberWord from '#lib/editor/NumberWord.svelte';
	import Parts from '#lib/editor/Parts.svelte';
	import TriggerPart from '#lib/editor/TriggerPart.svelte';
	import TrialPart from '#lib/editor/TrialPart.svelte';
	import Word from '#lib/editor/Word.svelte';
	import type { Automation, Mode, Numbered, Scene } from '#lib/model.ts';

	const connection = getConnection();
	const id = $derived(browser ? Number(page.url.searchParams.get('id')) || null : null);

	let draft = $state<Automation>();
	const limited = $derived(draft && 'max' in draft.mode ? draft.mode : undefined);
	let scenes = $state.raw<Numbered<Scene>[]>([]);
	let problem = $state('');

	// Une reconnexion ne doit pas effacer la phrase en cours.
	$effect(() => {
		if (connection.status === 'open' && !draft) void load();
	});

	async function load() {
		try {
			const [automations, known] = await Promise.all([
				read<Numbered<Automation>[]>('automations'),
				read<Numbered<Scene>[]>('scenes')
			]);
			scenes = known;
			if (!id) {
				draft = newAutomation();
				return;
			}
			const found = automations.find((automation) => automation.id === id);
			if (!found) {
				problem = 'Cette automatisation n’existe plus.';
				return;
			}
			const { id: _, ...automation } = found;
			draft = automation;
		} catch {
			problem = 'L’automatisation n’a pas pu être lue.';
		}
	}
</script>

<svelte:head><title>{draft?.name || 'Automatisation'} · Rusty Home</title></svelte:head>

<main>
	{#if draft}
		<EditorPage
			title={id ? 'Modifier l’automatisation' : 'Nouvelle automatisation'}
			path="automations"
			{id}
			consent="Enregistrer l’automatisation « {draft.name} ». Elle agira ensuite toute seule."
			bind:draft
		>
			<section>
				<h2>Quand</h2>
				<Parts bind:parts={draft.triggers} link="ou quand" least={1}>
					{#snippet part(index)}
						{#if draft}<TriggerPart bind:trigger={draft.triggers[index]} />{/if}
					{/snippet}
				</Parts>
				<AddPart
					label="Ou quand"
					kinds={TRIGGER_KINDS}
					onadd={(kind) => draft?.triggers.push(newTrigger(kind))}
				/>
			</section>

			<section>
				<h2>Seulement si</h2>
				{#if draft.conditions.length > 0}
					<Parts bind:parts={draft.conditions} link="et">
						{#snippet part(index)}
							{#if draft}<ConditionPart bind:condition={draft.conditions[index]} />{/if}
						{/snippet}
					</Parts>
				{/if}
				<AddPart
					label={draft.conditions.length > 0 ? 'Et si' : 'Ajouter une condition'}
					kinds={CONDITION_KINDS}
					onadd={(kind) => draft?.conditions.push(newCondition(kind))}
				/>
			</section>

			<section>
				<h2>Alors</h2>
				<ActionParts bind:actions={draft.actions} {scenes} least={1} />
			</section>

			<p class="mode">
				Si cela se reproduit avant la fin,
				<Word
					label="Si cela se reproduit avant la fin"
					value={draft.mode.type}
					options={MODE_NAMES.map(([value, label]) => ({ value, label }))}
					onchange={(type) => {
						if (draft) draft.mode = newMode(type as Mode['type']);
					}}
				/>
				{#if limited}
					avec au plus
					<NumberWord
						label="Nombre d’exécutions"
						value={limited.max}
						min={1}
						max={20}
						unit="fois"
						onchange={(max) => (limited.max = Math.round(max))}
					/>
				{/if}
			</p>

			<TrialPart {draft} {scenes} />
		</EditorPage>
	{:else if problem}
		<p role="alert">{problem} <a href="/automatisations/">Retour aux automatisations</a></p>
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

	.mode {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2);
		padding-top: var(--space-4);
		border-top: var(--hairline) solid var(--edge);
	}
</style>
