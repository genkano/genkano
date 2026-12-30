<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { request } from '#lib/api.ts';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Lamp } from '#lib/lighting.ts';
	import type { Floor, Theme } from '#lib/model.ts';
	import { CORNERS, hueName, lightName, PRESETS, same, styleOf } from '#lib/theme.ts';
	import Button from './Button.svelte';
	import Choice from './Choice.svelte';
	import FloorPlan from './FloorPlan.svelte';
	import Slider from './Slider.svelte';

	let { saved }: { saved: Theme } = $props();

	const connection = getConnection();
	const shown = $derived(connection.draft ?? saved);
	const changed = $derived(!same(shown, saved));

	let busy = $state(false);
	let problem = $state<string | null>(null);

	// Quitter la page sans enregistrer rend son apparence à l'écran.
	$effect(() => () => {
		connection.draft = null;
	});

	function change(part: Partial<Theme>) {
		problem = null;
		connection.draft = { ...shown, ...part };
	}

	async function save() {
		if (busy) return;
		const theme = $state.snapshot(shown);
		busy = true;
		problem = await request('PUT', 'theme', theme);
		busy = false;
		if (problem) return;
		// Le message du serveur peut suivre la réponse : l'ancien thème ne doit pas revenir entre les deux.
		connection.live.theme = theme;
		if (connection.draft && same(connection.draft, theme)) connection.draft = null;
	}

	const room = (id: string, name: string, x: number, y: number, width: number, length: number) => ({
		id,
		name,
		area: { x, y, width, length }
	});
	const floor: Floor = {
		id: 'exemple',
		name: t('Exemple'),
		width: 900,
		length: 420,
		rooms: [
			room('salon', t('Salon'), 0, 0, 400, 420),
			room('cuisine', t('Cuisine'), 400, 0, 500, 200),
			room('chambre', t('Chambre'), 400, 200, 500, 220)
		]
	};
	const lamp = (room: string, x: number, y: number, brightness: number): Lamp => ({
		id: room,
		name: room,
		room,
		position: { x, y },
		on: brightness > 0,
		brightness,
		available: true,
		busy: false
	});
	const lamps = [
		lamp('salon', 130, 170, 80),
		lamp('cuisine', 640, 90, 0),
		lamp('chambre', 640, 300, 10)
	];
</script>

<fieldset class="presets">
	<legend>{t('Partir d’un thème')}</legend>
	<div>
		{#each PRESETS as { name, theme } (name)}
			<label>
				<input
					type="radio"
					name="preset"
					value={name}
					checked={same(theme, shown)}
					onchange={() => change(theme)}
				/>
				<span class="swatch" data-look style={styleOf(theme)}><i></i><i></i><i></i></span>
				{name}
			</label>
		{/each}
	</div>
</fieldset>

<div class="sample" inert aria-hidden="true">
	<FloorPlan {floor} {lamps} ready ontoggle={() => {}} />
</div>

<div class="panel">
	<Slider
		label={t('Couleur de la maison')}
		value={shown.hue}
		max={359}
		text={hueName(shown.hue)}
		tint="hue"
		onchange={(hue) => change({ hue })}
	/>
	<Slider
		label={t('Intensité')}
		value={shown.vividness}
		text={t('{value} %', { value: shown.vividness })}
		tint="strength"
		onchange={(vividness) => change({ vividness })}
	/>
	<Slider
		label={t('Couleur de la lumière')}
		value={shown.light}
		min={40}
		max={140}
		text={lightName(shown.light)}
		tint="light"
		onchange={(light) => change({ light })}
	/>
	<Choice
		label={t('Coins')}
		options={CORNERS}
		value={shown.corners}
		onchange={(corners) => change({ corners })}
	/>
</div>

{#if problem}<p role="alert">{problem}</p>{/if}
<div class="buttons">
	<Button disabled={!changed} aria-busy={busy} onclick={save}>
		{t('Enregistrer pour la maison')}
	</Button>
	{#if changed}
		<Button variant="outlined" onclick={() => (connection.draft = null)}>{t('Annuler')}</Button>
	{/if}
</div>

<style>
	.presets {
		min-width: 0;
		margin: 0;
		padding: 0;
		border: 0;
	}

	legend {
		margin-bottom: var(--space-2);
		padding: 0;
		font-weight: var(--strong);
	}

	.presets > div {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(6rem, 1fr));
		gap: var(--space-3);
	}

	.presets label {
		display: grid;
		gap: var(--space-1);
		cursor: pointer;
	}

	.presets label:has(:checked) {
		font-weight: var(--strong);
	}

	.presets input {
		position: absolute;
		appearance: none;
	}

	/* Un petit plan aux couleurs du thème : une pièce allumée, deux éteintes. */
	.swatch {
		display: grid;
		grid-template: 1fr 1fr / 2fr 3fr;
		gap: var(--line);
		height: 4rem;
		padding: var(--gap);
		border-radius: var(--radius);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	.swatch i {
		border-radius: calc(var(--radius) / 2);
		background: var(--floor);
	}

	.swatch i:first-child {
		grid-row: 1 / 3;
		background: var(--light);
	}

	.presets label:has(:checked) .swatch,
	.presets label:has(:focus-visible) .swatch {
		outline: var(--line) solid currentColor;
		outline-offset: 2px;
	}

	.presets label:has(:focus-visible) {
		text-decoration: underline;
	}

	.panel {
		display: grid;
		gap: var(--space-5);
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--panel);
		box-shadow: var(--raised);
		color: var(--on-panel);
	}

	.buttons {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-3);
	}

	[role='alert'] {
		font-weight: var(--strong);
	}
</style>
