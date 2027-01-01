<script lang="ts">
	import { t } from '#lib/i18n/index.ts';
	import { offerText } from '#lib/store.ts';
	import { getVersions } from '#lib/versions.svelte.ts';
	import Button from './Button.svelte';
	import Spinner from './Spinner.svelte';

	/** Toutes les mises à jour sont finies, réussies ou non. */
	let { onchange }: { onchange?: () => Promise<void> } = $props();

	const versions = getVersions();
	const { updates, work } = $derived(versions);
	const many = $derived(work !== undefined && work.ids.length > 1);
	const current = $derived(versions.offers?.find(({ id }) => id === versions.installing));

	async function updateAll() {
		await versions.install(updates.map(({ id }) => id));
		await onchange?.();
	}
</script>

{#if many || updates.length > 1}
	<section aria-label={t('Nouvelles versions')}>
		<p role="status">
			{#if many && work && current}
				{t('Mise à jour de {name}, {step} sur {count}.', {
					name: offerText(current, current.name),
					step: work.at + 1,
					count: work.ids.length
				})}
			{:else}
				{t('{count} extensions ont une nouvelle version.', { count: updates.length })}
			{/if}
		</p>
		<Button
			confirm={t('Mettre à jour toutes les extensions depuis le magasin.')}
			aria-busy={many}
			disabled={work !== undefined}
			onclick={updateAll}
		>
			{#if many}<Spinner />{t('Mise à jour en cours')}{:else}{t('Tout mettre à jour')}{/if}
		</Button>
	</section>
{/if}

<style>
	section {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-3);
		padding: var(--space-4);
		border-radius: var(--radius-large);
		background: var(--paper);
		box-shadow: var(--raised);
	}

	p {
		font-weight: var(--strong);
	}
</style>
