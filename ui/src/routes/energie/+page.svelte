<script lang="ts">
	import Button from '#lib/components/Button.svelte';
	import Choice from '#lib/components/Choice.svelte';
	import EnergyChart from '#lib/components/EnergyChart.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import {
		addressOf,
		before,
		comparison,
		energy,
		power,
		sharesOf,
		SPANS,
		stretch,
		total,
		totals,
		type Span
	} from '#lib/energy.ts';
	import { numberOf } from '#lib/live.ts';
	import type { Used } from '#lib/model.ts';
	import { Reader, REFRESH } from '#lib/reader.svelte.ts';

	/** Au-delà, la liste se déplie. */
	const FIRST = 8;

	const { live } = $derived(getConnection());

	let now = $state.raw(new Date());
	let span = $state<Span>('day');
	/** Combien de durées en arrière. */
	let back = $state(0);
	let by = $state<'device' | 'room'>('device');
	let open = $state(false);

	$effect(() => {
		const timer = setInterval(() => (now = new Date()), REFRESH);
		return () => clearInterval(timer);
	});

	const wanted = $derived({ span, back, ...stretch(span, now, back) });
	const current = new Reader<typeof wanted, Used[]>(
		() => wanted,
		({ edges }) => addressOf(edges)
	);
	const past = $derived(before(span, now, back));
	const previous = new Reader<Date[], Used[]>(() => past, addressOf);

	const shown = $derived(current.loaded);
	const used = $derived(shown?.answer ?? []);
	const all = $derived(total(used));
	const compared = $derived(
		shown?.address === current.address && previous.loaded?.address === previous.address
			? comparison(span, back, all, previous.loaded.answer)
			: undefined
	);
	const shares = $derived(sharesOf(used, live.home, by));
	const watts = $derived(
		live.home.devices
			.filter(({ id }) => !live.unavailable.includes(id))
			.reduce((sum, { id }) => sum + (numberOf(live, id, 'consumption') ?? 0), 0)
	);
</script>

<svelte:head><title>Énergie · Rusty Home</title></svelte:head>

<main>
	<PageHeader title="Énergie">
		<p class="now">En ce moment <strong>{power(watts)}</strong></p>
	</PageHeader>
	<Notices />
	<div class="filters">
		<Choice
			label="Durée"
			quiet
			options={SPANS}
			value={span}
			onchange={(next) => {
				span = next;
				back = 0;
			}}
		/>
		<div class="steps">
			<Button variant="plain" aria-label="Durée précédente" onclick={() => back++}>
				<Icon name="back" />
			</Button>
			<h2 aria-live="polite">{wanted.name}</h2>
			<Button
				variant="plain"
				aria-label="Durée suivante"
				disabled={back === 0}
				onclick={() => back--}
			>
				<span class="forward"><Icon name="back" /></span>
			</Button>
		</div>
	</div>
	{#if current.failed}
		<p role="status">L’énergie n’a pas pu être lue. Nouvel essai dans cinq minutes.</p>
	{/if}
	{#if shown}
		<div class={['columns', { old: shown.address !== current.address }]}>
			<section aria-label="Total">
				<p class="total">{energy(all)}</p>
				<p class="compared">{compared ?? ''}</p>
				{#key shown.address}
					<EnergyChart
						label="énergie, {shown.wanted.name}"
						span={shown.wanted.span}
						edges={shown.wanted.edges}
						values={totals(used, shown.wanted.edges.length - 1)}
					/>
				{/key}
			</section>
			<section aria-labelledby="shares">
				<div class="head">
					<h2 id="shares">Ce qui consomme</h2>
					<Choice
						label="Regrouper"
						quiet
						options={[
							{ value: 'device', name: 'Appareils' },
							{ value: 'room', name: 'Pièces' }
						]}
						value={by}
						onchange={(next) => (by = next)}
					/>
				</div>
				{#if shares.length > 0}
					<ol>
						{#each open ? shares : shares.slice(0, FIRST) as share (share.key)}
							<li>
								<span class="name">
									{share.name}{#if share.detail}<small>{share.detail}</small>{/if}
								</span>
								<span class="amount">
									{energy(share.joules)}<small>{Math.round(share.percent)}&nbsp;%</small>
								</span>
								<span class="gauge" aria-hidden="true">
									<span style:width="{(share.joules / shares[0].joules) * 100}%"></span>
								</span>
							</li>
						{/each}
					</ol>
					{#if shares.length > FIRST}
						<Button variant="plain" aria-expanded={open} onclick={() => (open = !open)}>
							{open ? 'Voir moins' : `Voir les ${shares.length}`}
						</Button>
					{/if}
				{:else}
					<p>
						Aucune énergie mesurée. Une prise ou un appareil qui donne sa puissance apparaît ici
						après cinq minutes.
					</p>
				{/if}
			</section>
		</div>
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

	.now {
		padding: var(--space-1) var(--space-3);
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
		font-size: var(--text-s);
		font-variant-numeric: tabular-nums;
	}

	.filters,
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-3);
	}

	.steps {
		display: flex;
		align-items: center;
	}

	@media (max-width: 47.99rem) {
		.steps {
			flex: 1 1 100%;
			justify-content: space-between;
		}
	}

	.steps h2 {
		min-width: 11rem;
		font-size: var(--text-m);
		font-weight: var(--strong);
		text-align: center;
	}

	.forward {
		display: grid;
		transform: scaleX(-1);
	}

	.columns {
		display: grid;
		gap: var(--space-5);
		align-items: start;
		transition: opacity var(--fast) var(--ease);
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
	}

	section h2 {
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	.total {
		font-size: var(--text-display);
		font-weight: var(--strong);
		line-height: 1.1;
	}

	.compared {
		min-height: 1.5em;
	}

	ol {
		display: grid;
		gap: var(--space-4);
		margin: var(--space-3) 0 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		gap: var(--space-1) var(--space-3);
	}

	small {
		margin-left: var(--space-2);
		font-size: var(--text-s);
	}

	.name {
		overflow-wrap: anywhere;
	}

	.amount {
		font-variant-numeric: tabular-nums;
	}

	.amount small {
		display: inline-block;
		min-width: 2.5rem;
		text-align: end;
	}

	.gauge {
		grid-column: 1 / -1;
		overflow: hidden;
		height: var(--gauge);
		border-radius: var(--radius);
		background: color-mix(in srgb, var(--ink) 10%, transparent);
	}

	.gauge span {
		display: block;
		height: 100%;
		border-radius: inherit;
		background: var(--used);
	}

	@media (min-width: 64rem) {
		.columns {
			grid-template-columns: minmax(0, 1fr) 24rem;
		}
	}
</style>
