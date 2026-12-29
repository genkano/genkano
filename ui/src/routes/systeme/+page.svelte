<script lang="ts">
	import Button from '#lib/components/Button.svelte';
	import Slider from '#lib/components/Slider.svelte';

	const colors = [
		{ name: 'ground', text: 'ink', use: 'Fond de l’écran' },
		{ name: 'paper', text: 'ink', use: 'Carte et champ' },
		{ name: 'floor', text: 'on-floor', use: 'Pièce éteinte' },
		{ name: 'light', text: 'on-light', use: 'Pièce allumée' },
		{ name: 'glow', text: 'on-light', use: 'Halo d’une lampe' },
		{ name: 'panel', text: 'on-panel', use: 'Panneau de réglage' },
		{ name: 'action', text: 'on-action', use: 'Bouton principal' }
	];
	const texts = [
		{ size: 'display', weight: 'strong', sample: '80 %' },
		{ size: 'xl', weight: 'strong', sample: 'Maison' },
		{ size: 'heading', weight: 'strong', sample: 'Seulement si' },
		{ size: 'l', weight: 'strong', sample: 'Lampadaire' },
		{ size: 'm', weight: 'regular', sample: '3 pièces allumées' },
		{ size: 's', weight: 'regular', sample: 'Éteint' },
		{ size: 'xs', weight: 'regular', sample: 'Apparence' }
	];
	const spaces = [1, 2, 3, 4, 5, 6];

	let brightness = $state(80);
</script>

<svelte:head><title>Système visuel · Rusty Home</title></svelte:head>

<main>
	<header>
		<h1>Système visuel</h1>
		<p>
			Plan vivant suit le <a href="/apparence/">thème de la maison</a>, de jour comme de nuit.
		</p>
	</header>

	<section>
		<h2>Couleurs</h2>
		<ul class="colors">
			{#each colors as { name, text, use } (name)}
				<li style:background="var(--{name})" style:color="var(--{text})">
					<strong>{use}</strong><code>--{name}</code>
				</li>
			{/each}
		</ul>
	</section>

	<section>
		<h2>Typographie</h2>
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
		<h2>Espacements</h2>
		<ul>
			{#each spaces as space (space)}
				<li class="space">
					<span style:width="var(--space-{space})"></span><code>--space-{space}</code>
				</li>
			{/each}
		</ul>
	</section>

	<section>
		<h2>Commandes</h2>
		<div class="panel">
			<Slider
				label="Lampadaire"
				value={brightness}
				text={brightness === 0 ? 'Éteint' : `${brightness} %`}
				onchange={(value) => (brightness = value)}
			/>
		</div>
		<div class="buttons">
			<Button onclick={() => (brightness = 100)}>Plein feu</Button>
			<Button variant="outlined" onclick={() => (brightness = 0)}>Éteindre</Button>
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
