<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { onMount } from 'svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import { getWall } from '#lib/wall.svelte.ts';
	import { RESTS } from '#lib/wall.ts';
	import Button from './Button.svelte';
	import Choice from './Choice.svelte';
	import Picker from './Picker.svelte';
	import Switch from './Switch.svelte';

	const connection = getConnection();
	const wall = getWall();
	const { on, board, rest } = $derived(wall.settings);

	$effect(() => {
		if (on && connection.status === 'open') void connection.loadBoards();
	});

	const views = $derived([
		{ value: '', label: t('Le plan') },
		...(connection.boards ?? []).map(({ id, name }) => ({ value: String(id), label: name }))
	]);

	/** Le navigateur sait masquer ses barres, et ne le fait pas encore. */
	let windowed = $state(false);
	const look = () => {
		windowed = document.fullscreenEnabled === true && !document.fullscreenElement;
	};
	onMount(look);
</script>

<svelte:document onfullscreenchange={look} />

<div class="line">
	<div>
		<h3>{t('Tablette murale')}</h3>
		<p>
			{t(
				'Un accueil sans menu, à lire de loin, qui reste allumé. Connecte de préférence la tablette avec un compte de membre : chacun peut la toucher.'
			)}
		</p>
	</div>
	<Switch
		label={t('Tablette murale sur cet écran')}
		checked={on}
		onchange={(next) => wall.change({ on: next })}
	/>
</div>

{#if on}
	<div class="field">
		<span aria-hidden="true">{t('À l’accueil')}</span>
		<Picker
			label={t('À l’accueil de la tablette')}
			value={views.some(({ value }) => value === String(board)) ? String(board) : ''}
			options={views}
			onchange={(value) => wall.change({ board: value ? Number(value) : null })}
		/>
	</div>
	<Choice
		label={t('Se met au repos après')}
		options={RESTS}
		value={String(rest)}
		onchange={(value) => wall.change({ rest: Number(value) })}
	/>
	{#if wall.light === 'refused'}
		<p>
			{t(
				'Ce navigateur ne laisse pas la page garder l’écran allumé. Règle la mise en veille de la tablette sur « jamais ».'
			)}
		</p>
	{/if}
	{#if windowed}
		<div>
			<Button variant="outlined" onclick={() => document.documentElement.requestFullscreen()}>
				{t('Passer en plein écran')}
			</Button>
		</div>
	{/if}
{/if}

<style>
	.line {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-5);
	}

	h3,
	.field span {
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	h3 {
		margin: 0;
	}

	.field {
		display: grid;
		gap: var(--space-2);
		justify-items: start;
	}
</style>
