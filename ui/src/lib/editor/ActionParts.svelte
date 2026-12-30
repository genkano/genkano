<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { ACTION_KINDS, newAction } from '#lib/automation.ts';
	import type { Action, Numbered, Scene } from '#lib/model.ts';
	import ActionParts from './ActionParts.svelte';
	import AddPart from './AddPart.svelte';
	import ConditionPart from './ConditionPart.svelte';
	import DurationWord from './DurationWord.svelte';
	import OrderPart from './OrderPart.svelte';
	import Parts from './Parts.svelte';
	import Word from './Word.svelte';

	interface Props {
		actions: Action[];
		scenes: Numbered<Scene>[];
		least?: number;
	}

	let { actions = $bindable(), scenes, least = 0 }: Props = $props();

	const kinds = $derived(ACTION_KINDS.filter(([kind]) => kind !== 'scene' || scenes.length > 0));
</script>

<div class="actions">
	<Parts bind:parts={actions} link={t('puis')} {least} ordered>
		{#snippet part(index)}
			{const action = $derived(actions[index])}
			{#if action.do === 'command'}
				<OrderPart
					order={action}
					onchange={(order) => (actions[index] = { do: 'command', ...order })}
				/>
			{:else if action.do === 'scene'}
				{t('appliquer la scène')}
				<Word
					label={t('Scène')}
					value={action.scene ? String(action.scene) : ''}
					options={scenes.map(({ id, name }) => ({ value: String(id), label: name }))}
					onchange={(id) => (action.scene = Number(id))}
				/>
			{:else if action.do === 'wait'}
				{t('attendre')}
				<DurationWord seconds={action.seconds} onchange={(seconds) => (action.seconds = seconds)} />
			{:else}
				<ConditionPart bind:condition={action.condition} lead={t('si')} />
				<div class="branch">
					<strong>{t('alors')}</strong>
					<ActionParts bind:actions={action.then} {scenes} />
				</div>
				<div class="branch">
					<strong>{t('sinon')}</strong>
					<ActionParts
						bind:actions={() => action.else ?? [], (next) => (action.else = next)}
						{scenes}
					/>
				</div>
			{/if}
		{/snippet}
	</Parts>
	<AddPart
		label={actions.length > 0 ? t('Puis') : t('Ajouter une action')}
		{kinds}
		onadd={(kind) => (actions = [...actions, newAction(kind)])}
	/>
</div>

<style>
	.actions {
		display: grid;
		gap: var(--space-3);
		min-width: 0;
	}

	.branch {
		display: grid;
		flex: 1 1 100%;
		gap: var(--space-2);
		min-width: 0;
		margin-right: calc(-1 * var(--tools));
		padding-left: var(--space-3);
		border-left: var(--line) solid var(--ink);
	}

	strong {
		font-weight: var(--strong);
	}
</style>
