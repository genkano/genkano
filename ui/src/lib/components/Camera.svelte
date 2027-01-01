<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { Viewer } from '#lib/camera.svelte.ts';
	import type { Device } from '#lib/model.ts';
	import Button from './Button.svelte';

	let { device, disabled }: { device: Device; disabled: boolean } = $props();

	// Chaque caméra a son propre composant.
	// svelte-ignore state_referenced_locally
	const viewer = new Viewer(device.id);
	$effect(() => () => viewer.stop());

	const named = (text: string) => `${text}, ${device.name}`;
</script>

<svelte:document
	onvisibilitychange={() => {
		if (document.hidden) viewer.stop();
	}}
/>

<div class="camera">
	{#if viewer.status !== 'idle'}
		<div class="picture">
			<!-- svelte-ignore a11y_media_has_caption -- une image en direct n'a pas de sous-titres -->
			<video
				autoplay
				playsinline
				muted
				controls={viewer.status === 'playing'}
				aria-label={t('Image en direct de {name}', { name: device.name })}
				srcObject={viewer.stream ?? undefined}
				onplaying={() => viewer.shown()}
			></video>
			{#if viewer.status === 'waiting'}
				<p role="status">
					{viewer.slow
						? t('La caméra se réveille. Cela prend parfois une trentaine de secondes.')
						: t('Connexion à la caméra')}
				</p>
			{/if}
		</div>
		<Button variant="outlined" aria-label={named(t('Arrêter'))} onclick={() => viewer.stop()}>
			{t('Arrêter')}
		</Button>
	{:else}
		{#if viewer.problem}<p role="alert">{viewer.problem}</p>{/if}
		<Button
			variant="light"
			aria-label={named(t('Voir en direct'))}
			{disabled}
			onclick={() => viewer.start()}
		>
			{t('Voir en direct')}
		</Button>
	{/if}
</div>

<style>
	.camera {
		display: grid;
		gap: var(--space-3);
	}

	.picture {
		position: relative;
		display: grid;
		aspect-ratio: 16 / 9;
		overflow: hidden;
		border-radius: var(--radius);
		background: var(--rest);
		color: var(--on-rest);
	}

	video {
		width: 100%;
		height: 100%;
		object-fit: contain;
	}

	.picture p {
		position: absolute;
		inset: 0;
		display: grid;
		place-items: center;
		padding: var(--space-3);
		text-align: center;
	}
</style>
