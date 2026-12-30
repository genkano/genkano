<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { ask } from '#lib/api.ts';
	import { triggerText } from '#lib/automation.ts';
	import Button from '#lib/components/Button.svelte';
	import TraceStory from '#lib/components/TraceStory.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { moment } from '#lib/format.ts';
	import type { Automation, Numbered, Scene, Trace } from '#lib/model.ts';
	import { trialText } from '#lib/trace.ts';
	import TimeWord from './TimeWord.svelte';
	import Word from './Word.svelte';

	let { draft, scenes }: { draft: Automation; scenes: Numbered<Scene>[] } = $props();

	const connection = getConnection();
	const names = $derived({ home: connection.live.home, scenes });

	let chosen = $state(0);
	let time = $state('');
	let forced = $state(false);
	let busy = $state(false);
	let problem = $state('');
	let played = $state.raw<{ automation: Automation; trace: Trace }>();
	let section: HTMLElement;

	const index = $derived(Math.min(chosen, draft.triggers.length - 1));
	const timed = $derived(['time', 'sun'].includes(draft.triggers[index].on));
	/** Une phrase changée depuis l'essai ne correspond plus au résultat. */
	const shown = $derived(
		played && JSON.stringify(played.automation) === JSON.stringify(draft) ? played : undefined
	);

	async function play() {
		// Un mot reste à choisir : le navigateur le montre. Le nom peut attendre.
		const missing = section
			.closest('form')
			?.querySelector<HTMLInputElement | HTMLTextAreaElement>(
				'[data-slot="select-form-input"]:invalid, [data-slot="time-input-segment"]:invalid'
			);
		if (missing) {
			missing.reportValidity();
			return;
		}
		busy = true;
		const automation = $state.snapshot(draft) as Automation;
		const result = await ask<Trace>('automations/trial', {
			automation: { ...automation, name: automation.name.trim() || t('Essai') },
			trigger: index,
			time: timed || !time ? undefined : time,
			forced
		});
		busy = false;
		problem = 'problem' in result ? result.problem : '';
		played = 'answer' in result ? { automation, trace: result.answer } : undefined;
	}
</script>

<section bind:this={section}>
	<h2>{t('Essayer')}</h2>
	<p>{t('L’essai raconte ce qui se passerait. Rien n’est envoyé aux appareils.')}</p>
	<div class="words">
		{#if draft.triggers.length > 1}
			{t('quand')}
			<Word
				label={t('Déclencheur à jouer')}
				value={String(index)}
				options={draft.triggers.map((trigger, index) => ({
					value: String(index),
					label: triggerText(trigger, names)
				}))}
				onchange={(value) => (chosen = Number(value))}
			/>
		{/if}
		{#if !timed}
			<Word
				label={t('Moment de l’essai')}
				value={time ? 'at' : 'now'}
				options={[
					{ value: 'now', label: t('maintenant') },
					{ value: 'at', label: t('à|at') }
				]}
				onchange={(value) => (time = value === 'at' ? '22:00' : '')}
			/>
			{#if time}<TimeWord label={t('Heure de l’essai')} bind:value={time} />{/if}
		{/if}
		{#if draft.conditions.length > 0}
			<Word
				label={t('Conditions de l’essai')}
				value={String(forced)}
				options={[
					{ value: 'false', label: t('en vérifiant les conditions') },
					{ value: 'true', label: t('même si une condition manque') }
				]}
				onchange={(value) => (forced = value === 'true')}
			/>
		{/if}
	</div>
	<div>
		<Button variant="outlined" aria-busy={busy} onclick={play}>
			{t('Essayer sans rien envoyer')}
		</Button>
	</div>
	<div class="result" role="status">
		{#if problem}
			<strong>{problem}</strong>
		{:else if shown}
			<strong>{trialText(shown.trace)}</strong>
			<span>{moment(shown.trace.at_ms, new Date())}</span>
			<TraceStory {...shown} {names} />
		{/if}
	</div>
</section>

<style>
	section {
		display: grid;
		gap: var(--space-3);
		min-width: 0;
		padding-top: var(--space-4);
		border-top: var(--hairline) solid var(--edge);
	}

	h2 {
		font-size: var(--text-heading);
		font-weight: var(--strong);
		line-height: 1.1;
	}

	.words {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2);
		font-size: var(--text-l);
	}

	.result {
		display: grid;
		gap: var(--space-2);
	}

	.result:empty {
		display: none;
	}

	strong {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}
</style>
