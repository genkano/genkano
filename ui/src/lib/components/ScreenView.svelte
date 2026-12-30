<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { said } from '#lib/i18n/phrases.ts';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { amount, UNITS } from '#lib/format.ts';
	import { commonTicks } from '#lib/history.ts';
	import { totalOf } from '#lib/live.ts';
	import type { ExtensionScreen, ScreenPage, Settings } from '#lib/model.ts';
	import { Reader } from '#lib/reader.svelte.ts';
	import { addressOf, changed, requestOf, settingsOf } from '#lib/screen.ts';
	import BarChart from './BarChart.svelte';
	import Chart from './Chart.svelte';
	import Notices from './Notices.svelte';
	import PageHeader from './PageHeader.svelte';
	import Ranking from './Ranking.svelte';
	import ScreenControls from './ScreenControls.svelte';

	/** Dessine ce qu'une extension décrit : ses textes viennent d'elle, jamais son dessin. */
	let { screen }: { screen: ExtensionScreen } = $props();

	const { live } = $derived(getConnection());
	const settings = $derived(settingsOf(page.url.searchParams));

	const reader = new Reader<{ screen: ExtensionScreen; settings: Settings }, ScreenPage>(
		() => ({ screen, settings }),
		({ screen, settings }) => requestOf(screen, settings),
		// Ce que l'extension a choisi la première fois ne change pas tout seul.
		({ screen, settings }, answer) => requestOf(screen, changed(settings, answer, {}))
	);
	const shown = $derived(reader.loaded);
	const old = $derived(shown?.address !== reader.address);
	const ticks = $derived(
		commonTicks(
			(shown?.answer.sections ?? [])
				.flatMap(({ contents }) => contents)
				.filter((content) => content.content === 'curve')
		)
	);
	/** Le moment montré sur toutes les courbes. */
	let at = $state<number>();

	function change(next: Settings) {
		if (!shown) return;
		at = undefined;
		// Un choix fait pendant un chargement part des derniers réglages demandés.
		const kept = old ? { ...shown.answer, settings: {} } : shown.answer;
		void goto(addressOf(screen, changed(settings, kept, next)), {
			replace: true,
			reset: false
		});
	}
</script>

<main>
	<PageHeader
		title={screen.shipped ? said(screen.title) : screen.title}
		text={shown?.answer.text ?? undefined}
	>
		{#if !screen.shipped}<p class="tag">{t('Extension {name}', { name: screen.name })}</p>{/if}
		{#if shown?.answer.now}
			{const { label, capability } = $derived(shown.answer.now)}
			<p class="tag">
				{label} <strong>{amount(UNITS[capability], totalOf(live, capability))}</strong>
			</p>
		{/if}
	</PageHeader>
	<Notices />
	{#if reader.failed}
		<p role="status">{t('Cet écran n’a pas pu être lu. Nouvel essai dans cinq minutes.')}</p>
	{/if}
	{#if shown}
		{const { controls, arrangement, sections, note } = $derived(shown.answer)}
		{#if controls.length > 0}
			<div class={['controls', arrangement]}>
				<ScreenControls {controls} {settings} onchange={change} />
			</div>
		{/if}
		<div class={['sections', arrangement, { old }]}>
			{#each sections as section, index (index)}
				<section aria-label={section.label}>
					{#if section.title || section.controls.length > 0}
						<div class="head">
							{#if section.title}<h2>{section.title}</h2>{/if}
							<ScreenControls controls={section.controls} {settings} onchange={change} />
						</div>
					{/if}
					{#each section.contents as content, index (index)}
						{#if content.content === 'text'}
							<p>{content.text}</p>
						{:else if content.content === 'figure'}
							<div>
								<p class="figure">{content.value}</p>
								<p class="detail">{content.detail}</p>
							</div>
						{:else if content.content === 'bars'}
							{#key shown.address}<BarChart {...content} />{/key}
						{:else if content.content === 'ranking'}
							<Ranking unit={content.unit} shares={content.shares} />
						{:else if content.points.length > 0}
							<div>
								<Chart
									label={content.label}
									curve={content}
									unit={content.unit}
									ticks={ticks[content.unit]}
									small={arrangement === 'grid'}
									bind:at
								/>
							</div>
						{/if}
					{/each}
				</section>
			{/each}
		</div>
		{#if note}<p>{note}</p>{/if}
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-4);
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}

	.tag {
		padding: var(--space-1) var(--space-3);
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
		font-size: var(--text-s);
		font-variant-numeric: tabular-nums;
	}

	.controls,
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-3);
	}

	.controls.grid {
		justify-content: start;
	}

	.sections {
		display: grid;
		gap: var(--space-5);
		align-items: start;
		transition: opacity var(--fast) var(--ease);
	}

	.sections.grid {
		gap: var(--space-4);
	}

	.old {
		opacity: 0.5;
	}

	section {
		display: grid;
		gap: var(--space-2);
		min-width: 0;
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
		overflow-wrap: anywhere;
	}

	section h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.grid section {
		gap: 0;
		padding: var(--space-3) var(--space-5) var(--space-4);
	}

	.grid .head {
		flex-wrap: nowrap;
		min-height: var(--touch);
	}

	.grid h2 {
		font-size: var(--text-m);
	}

	.figure {
		font-size: var(--text-display);
		font-weight: var(--strong);
		line-height: 1.1;
	}

	.detail {
		min-height: 1.5em;
		margin-top: var(--space-2);
	}

	@media (min-width: 64rem) {
		.aside.sections {
			grid-template-columns: minmax(0, 1fr) 24rem;
		}

		.grid.sections {
			grid-template-columns: repeat(2, minmax(0, 1fr));
		}
	}
</style>
