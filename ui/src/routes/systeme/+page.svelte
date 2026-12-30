<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import Button from '#lib/components/Button.svelte';
	import Slider from '#lib/components/Slider.svelte';

	const colors = [
		{ name: 'ground', text: 'ink', use: t('Fond de l’écran') },
		{ name: 'paper', text: 'ink', use: t('Carte et champ') },
		{ name: 'floor', text: 'on-floor', use: t('Pièce éteinte') },
		{ name: 'light', text: 'on-light', use: t('Pièce allumée') },
		{ name: 'glow', text: 'on-light', use: t('Halo d’une lampe') },
		{ name: 'panel', text: 'on-panel', use: t('Panneau de réglage') },
		{ name: 'action', text: 'on-action', use: t('Bouton principal') }
	];
	const texts = [
		{ size: 'display', weight: 'strong', sample: '80 %' },
		{ size: 'xl', weight: 'strong', sample: t('Maison') },
		{ size: 'heading', weight: 'strong', sample: t('Seulement si') },
		{ size: 'l', weight: 'strong', sample: t('Lampadaire') },
		{ size: 'm', weight: 'regular', sample: t('3 pièces allumées') },
		{ size: 's', weight: 'regular', sample: t('Éteint') },
		{ size: 'xs', weight: 'regular', sample: t('Apparence') }
	];
	const spaces = [1, 2, 3, 4, 5, 6];

	let brightness = $state(80);
</script>

<svelte:head><title>{t('Système visuel')} · Rusty Home</title></svelte:head>

<main>
	<header>
		<h1>{t('Système visuel')}</h1>
		<p>
			{t('Plan vivant suit le')} <a href="/apparence/">{t('thème de la maison')}</a>{t(
				', de jour comme de nuit.'
			)}
		</p>
	</header>

	<section>
		<h2>{t('Couleurs')}</h2>
		<ul class="colors">
			{#each colors as { name, text, use } (name)}
				<li style:background="var(--{name})" style:color="var(--{text})">
					<strong>{use}</strong><code>--{name}</code>
				</li>
			{/each}
		</ul>
	</section>

	<section>
		<h2>{t('Typographie')}</h2>
		<ul>
			{#each texts as { size, weight, sample } (size)}
				<li class="text">
					<span style:font-size="var(--text-{size})" style:font-weight="var(--{weight})">
						{sample}
					</span>
					<code>--text-{size}</code>
				</li>
			{/each}
		</ul>
	</section>

	<section>
		<h2>{t('Espacements')}</h2>
		<ul>
			{#each spaces as space (space)}
				<li class="space">
					<span style:width="var(--space-{space})"></span><code>--space-{space}</code>
				</li>
			{/each}
		</ul>
	</section>

	<section>
		<h2>{t('Commandes')}</h2>
		<div class="panel">
			<Slider
				label={t('Lampadaire')}
				value={brightness}
				text={brightness === 0 ? t('Éteint') : t('{value} %', { value: brightness })}
				onchange={(value) => (brightness = value)}
			/>
		</div>
		<div class="buttons">
			<Button onclick={() => (brightness = 100)}>{t('Plein feu')}</Button>
			<Button variant="outlined" onclick={() => (brightness = 0)}>{t('Éteindre')}</Button>
		</div>
	</section>
</main>

<style>
	main {
		display: grid;
		gap: var(--space-6);
		max-width: 48rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	header p {
		margin-top: var(--space-2);
	}

	h2 {
		margin-bottom: var(--space-3);
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}

	code {
		font-size: var(--text-s);
	}

	.colors {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(10rem, 1fr));
		overflow: hidden;
		border-radius: var(--radius-large);
		box-shadow: var(--raised);
	}

	.colors li {
		display: flex;
		flex-direction: column;
		justify-content: flex-end;
		min-height: 7rem;
		padding: var(--space-3);
	}

	.text,
	.space {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-4);
		line-height: 1.4;
	}

	.space span {
		height: var(--space-4);
		background: var(--ink);
	}

	.panel {
		padding: var(--space-5);
		border-radius: var(--radius-large);
		background: var(--panel);
		color: var(--on-panel);
	}

	.buttons {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-3);
		margin-top: var(--space-4);
	}
</style>
