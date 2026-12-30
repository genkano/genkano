<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { CONDITION_KINDS, isNumber, newCondition, testKey, testsOf } from '#lib/automation.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Condition, Device } from '#lib/model.ts';
	import AddPart from './AddPart.svelte';
	import ConditionPart from './ConditionPart.svelte';
	import DayWords from './DayWords.svelte';
	import DeviceWord from './DeviceWord.svelte';
	import Parts from './Parts.svelte';
	import QuantityWord from './QuantityWord.svelte';
	import TimeWord from './TimeWord.svelte';
	import Word from './Word.svelte';

	interface Props {
		condition: Condition;
		/** Le mot devant la seule condition possible ici : il en change le genre. */
		lead?: string;
	}

	let { condition = $bindable(), lead }: Props = $props();

	const connection = getConnection();
	const id = $derived('device' in condition ? condition.device : undefined);
	const device = $derived(connection.live.home.devices.find((known) => known.id === id));
	const measure = $derived(
		condition.if === 'state' && isNumber(condition.test) ? condition.test : undefined
	);
	const choices = $derived(device ? testsOf(device, 'holds') : []);

	function chooseDevice(next: Device) {
		if (condition.if !== 'state') return;
		const key = testKey(condition.test);
		const known = testsOf(next, 'holds');
		if (!device || !known.some((choice) => choice.key === key)) condition.test = known[0].value;
		condition.device = next.id;
	}
</script>

{#if lead}
	<Word
		label={t('Genre de condition')}
		value={condition.if}
		text={lead}
		options={CONDITION_KINDS.map(([value, label]) => ({ value, label }))}
		onchange={(kind) => (condition = newCondition(kind as Condition['if']))}
	/>
{/if}

{#if condition.if === 'state'}
	<DeviceWord
		device={condition.device}
		keep={(device) => device.capabilities.length > 0}
		onchange={chooseDevice}
	/>
	{#if condition.device}
		<Word
			label={t('Son état')}
			value={testKey(condition.test)}
			options={choices.map(({ key, label }) => ({ value: key, label }))}
			onchange={(key) => {
				const next = choices.find((choice) => choice.key === key);
				if (next && condition.if === 'state') condition.test = next.value;
			}}
		/>
	{/if}
	{#if measure}
		<QuantityWord
			capability={measure.capability}
			value={measure.value}
			onchange={(value) => (measure.value = value)}
		/>
	{/if}
{:else if condition.if === 'time'}
	{t('il est entre')}
	<TimeWord label={t('Début')} bind:value={condition.after} />
	{t('et')}
	<TimeWord label={t('Fin')} bind:value={condition.before} />
	<DayWords
		days={condition.days}
		onchange={(days) => {
			if (condition.if === 'time') condition.days = days;
		}}
	/>
{:else if condition.if === 'sun'}
	<Word
		label={t('Jour ou nuit')}
		value={String(condition.up)}
		options={[
			{ value: 'false', label: t('il fait nuit') },
			{ value: 'true', label: t('il fait jour') }
		]}
		onchange={(up) => {
			if (condition.if === 'sun') condition.up = up === 'true';
		}}
	/>
{:else if condition.if === 'presence'}
	<Word
		label={t('Présence')}
		value={String(condition.home)}
		options={[
			{ value: 'true', label: t('quelqu’un est à la maison') },
			{ value: 'false', label: t('la maison est vide') }
		]}
		onchange={(home) => {
			if (condition.if === 'presence') condition.home = home === 'true';
		}}
	/>
{:else if condition.if === 'not'}
	<div class="group">
		<ConditionPart bind:condition={condition.condition} lead={t('il est faux que')} />
	</div>
{:else}
	<Word
		label={t('Combien de conditions')}
		value={condition.if}
		options={[
			{ value: 'any', label: t('au moins une est vraie') },
			{ value: 'all', label: t('toutes sont vraies') }
		]}
		onchange={(kind) => {
			if (condition.if === 'any' || condition.if === 'all') condition.if = kind as 'any' | 'all';
		}}
	/>
	<div class="group">
		<Parts
			bind:parts={condition.conditions}
			link={condition.if === 'any' ? t('ou') : t('et')}
			least={1}
		>
			{#snippet part(index)}
				{#if condition.if === 'any' || condition.if === 'all'}
					<ConditionPart bind:condition={condition.conditions[index]} />
				{/if}
			{/snippet}
		</Parts>
		<AddPart
			label={t('Ajouter au groupe')}
			kinds={CONDITION_KINDS}
			onadd={(kind) => {
				if (condition.if === 'any' || condition.if === 'all') {
					condition.conditions.push(newCondition(kind));
				}
			}}
		/>
	</div>
{/if}

<style>
	.group {
		display: flex;
		flex: 1 1 100%;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-3) var(--space-2);
		min-width: 0;
		/* Passe sous les boutons de la ligne. */
		margin-right: calc(-1 * var(--tools));
		padding-left: var(--space-3);
		border-left: var(--line) solid var(--ink);
	}

	.group > :global(ul) {
		flex: 1 1 100%;
	}
</style>
