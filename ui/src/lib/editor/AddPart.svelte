<script lang="ts" generics="Kind extends string">
	import { Menu, MenuContent, MenuItem, MenuTrigger } from '@ui-sdk/svelte/menu';
	import Icon from '#lib/components/Icon.svelte';

	interface Props {
		label: string;
		kinds: [Kind, string][];
		onadd: (kind: Kind) => void;
	}

	let { label, kinds, onadd }: Props = $props();
</script>

<Menu presentation="auto" onAction={(kind) => onadd(kind as Kind)}>
	<MenuTrigger class="add"><Icon name="plus" />{label}</MenuTrigger>
	<MenuContent class="popup">
		{#each kinds as [kind, name] (kind)}
			<MenuItem class="popup-item" value={kind}>{name}</MenuItem>
		{/each}
	</MenuContent>
</Menu>

<style>
	:global(.add) {
		display: inline-flex;
		align-items: center;
		justify-self: start;
		gap: var(--space-2);
		min-height: var(--touch);
		padding: 0 var(--space-4) 0 var(--space-3);
		border: 0;
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
		font-size: var(--text-m);
		font-weight: var(--strong);
	}
</style>
