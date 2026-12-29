<script lang="ts">
	import { untrack } from 'svelte';
	import { SvelteMap } from 'svelte/reactivity';
	import { PERIODS } from '#lib/board.ts';
	import Choice from '#lib/components/Choice.svelte';
	import ComparedCurve from '#lib/components/ComparedCurve.svelte';
	import Notices from '#lib/components/Notices.svelte';
	import PageHeader from '#lib/components/PageHeader.svelte';
	import Picker from '#lib/components/Picker.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { commonTicks, firstChoice, MEASURES, measuresOf } from '#lib/history.ts';
	import type { Curve, MeasureCapability, Period } from '#lib/model.ts';

	/** Au-delà, les courbes ne se comparent plus d'un coup d'œil. */
	const MOST = 6;

	const connection = getConnection();
	const { live } = $derived(connection);

	let wanted = $state<MeasureCapability>('temperature');
	let period = $state<Period>('day');
	/** Les courbes choisies pour chaque mesure. Sans choix, les premières. */
	let chosen = $state<Partial<Record<MeasureCapability, string[]>>>({});
	/** Le moment montré sur toutes les courbes. */
	let at = $state<number>();
	const curves = new SvelteMap<string, Curve>();

	const all = $derived(measuresOf(live.home.devices));
	const kinds = $derived(
		MEASURES.filter(({ value }) => all.some(({ capability }) => capability === value))
	);
	const capability = $derived(
		kinds.some(({ value }) => value === wanted) ? wanted : kinds[0]?.value
	);

	const places = $derived(
		new Map(
			live.home.floors.flatMap(({ rooms }) => rooms).map(({ id, name }) => [id, name] as const)
		)
	);
	const measures = $derived(
		all
			.filter((measure) => measure.capability === capability)
			.map((measure) => {
				const device = live.home.devices.find(({ id }) => id === measure.device);
				const room = places.get(device?.placement?.room ?? '');
				return { ...measure, name: device?.name ?? '', room };
			})
	);
	// Les valeurs reçues ensuite ne changent pas les courbes montrées.
	const first = $derived.by(() => {
		const known = measures;
		return untrack(() => firstChoice(known, live));
	});
	const keys = $derived((capability && chosen[capability]) ?? first);
	const shown = $derived(keys.flatMap((key) => measures.filter((measure) => measure.key === key)));
	const others = $derived(measures.filter(({ key }) => !keys.includes(key)));
	const ticks = $derived(capability ? commonTicks([...curves.values()], capability) : []);

	function choose(keys: string[]) {
		if (capability) chosen[capability] = keys;
	}
</script>

<svelte:head><title>Historique · Rusty Home</title></svelte:head>

<main>
	<PageHeader title="Historique" text="Compare les mesures de toute la maison." />
	<Notices />
	{#if capability}
		<div class="filters">
			<Choice
				label="Mesure"
				quiet
				options={kinds}
				value={capability}
				onchange={(next) => {
					wanted = next;
					at = undefined;
				}}
			/>
			<Choice
				label="Durée"
				quiet
				options={PERIODS}
				value={period}
				onchange={(next) => {
					period = next;
					at = undefined;
				}}
			/>
		</div>
		<ul>
			{#each shown as measure (measure.key)}
				<ComparedCurve
					{measure}
					title={measure.room ? `${measure.room}, ${measure.name}` : measure.name}
					{period}
					{ticks}
					bind:at
					onload={(key, curve) => {
						if (curve) curves.set(key, curve);
						else curves.delete(key);
					}}
					onremove={shown.length > 1
						? () => choose(keys.filter((key) => key !== measure.key))
						: undefined}
				/>
			{/each}
		</ul>
		{#if shown.length >= MOST}
			<p>Six courbes au plus. Retires-en une pour en voir une autre.</p>
		{:else if others.length > 0}
			<Picker
				label="Ajouter une courbe"
				text="Ajouter une courbe"
				value=""
				options={others.map(({ key, name, room }) => ({
					value: key,
					label: name,
					group: room ?? 'Sans pièce'
				}))}
				onchange={(key) => choose([...keys, key])}
			/>
		{/if}
	{:else if connection.status !== 'connecting'}
		<p>Aucun appareil ne mesure la température, l’humidité ou la consommation.</p>
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-4);
		justify-items: start;
		max-width: var(--page);
		margin-inline: auto;
		padding: var(--space-5);
	}

	main > :global(header) {
		width: 100%;
	}

	.filters {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-3);
	}

	ul {
		display: grid;
		gap: var(--space-4);
		width: 100%;
		margin: 0;
		padding: 0;
		list-style: none;
	}

	@media (min-width: 64rem) {
		ul {
			grid-template-columns: repeat(2, minmax(0, 1fr));
		}
	}
</style>
