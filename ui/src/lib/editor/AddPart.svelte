<script lang="ts" generics="Kind extends string">
	interface Props {
		label: string;
		kinds: [Kind, string][];
		onadd: (kind: Kind) => void;
	}

	let { label, kinds, onadd }: Props = $props();
</script>

<span class="add">
	<span aria-hidden="true">+ {label}</span>
	<select
		aria-label={label}
		value=""
		onchange={(event) => {
			onadd(event.currentTarget.value as Kind);
			event.currentTarget.value = '';
		}}
	>
		<option value="" disabled>{label}</option>
		{#each kinds as [kind, name] (kind)}<option value={kind}>{name}</option>{/each}
	</select>
</span>

<style>
	.add {
		display: inline-grid;
		position: relative;
		align-items: center;
		justify-self: start;
		min-height: var(--touch);
		padding: 0 var(--space-4);
		border: var(--line) dashed var(--ink);
		border-radius: var(--radius);
		font-size: var(--text-m);
		font-weight: var(--strong);
	}

	.add:has(:focus-visible) {
		outline: var(--line) solid var(--ink);
		outline-offset: 2px;
	}

	select {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		opacity: 0;
		font-size: var(--text-m);
		cursor: pointer;
	}

	option {
		background: var(--paper);
		color: var(--ink);
	}
</style>
