<script lang="ts">
	import Picker, { type PickerOption } from '#lib/components/Picker.svelte';

	interface Props {
		/** Ce que le mot règle, lu à voix haute. */
		label: string;
		value: string;
		options: PickerOption[];
		/** Le mot affiché, s'il diffère du choix de la liste. */
		text?: string;
		onchange: (value: string) => void;
	}

	let props: Props = $props();
</script>

<Picker look="word" {...props} />
