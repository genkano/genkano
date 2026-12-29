<script lang="ts">
	import { Button } from '@ui-sdk/svelte/button';
	import type { Snippet } from 'svelte';
	import type { HTMLAnchorAttributes } from 'svelte/elements';

	interface Props extends HTMLAnchorAttributes {
		href: string;
		children: Snippet;
	}

	let { href, children: content, ...rest }: Props = $props();
</script>

<!-- Un vrai lien, qu'un agent IA voit et suit comme un bouton. -->
<Button>
	{#snippet render({ props })}
		<a {...props} {...rest} {href}>{@render content()}</a>
	{/snippet}
</Button>
