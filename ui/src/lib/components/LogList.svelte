<script lang="ts">
	import { tick } from 'svelte';
	import { t } from '#lib/i18n/index.ts';
	import { byDay, second } from '#lib/logs.ts';
	import type { LogLine } from '#lib/model.ts';

	interface Props {
		lines: LogLine[];
		label: string;
		/** Le nom d'une extension à écrire devant ses messages, ou rien. */
		nameOf?: (id: string) => string | undefined;
		/** Le détail d'un travail : plus court, et sans les jours. */
		brief?: boolean;
		/** La liste suit les nouveaux messages, sauf si la personne est remontée. */
		following?: boolean;
	}

	let {
		lines,
		label,
		nameOf = (id) => id,
		brief = false,
		following = $bindable(true)
	}: Props = $props();

	const LEVELS: Partial<Record<LogLine['level'], string>> = {
		warning: t('Avertissement'),
		error: t('Erreur')
	};

	const days = $derived(byDay(lines));
	let list = $state<HTMLElement>();

	export function toEnd() {
		following = true;
		list?.scrollTo({ top: list.scrollHeight });
	}

	$effect(() => {
		void lines;
		if (list && following) void tick().then(toEnd);
	});
</script>

<!-- Défile au clavier. Une lecture à voix haute de chaque nouveau message serait sans fin. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
	class={['log', { brief }]}
	role="log"
	aria-live="off"
	aria-label={label}
	tabindex="0"
	bind:this={list}
	onscroll={({ currentTarget: { scrollTop, scrollHeight, clientHeight } }) =>
		(following = scrollHeight - scrollTop - clientHeight < 24)}
>
	{#each days as { day, lines }, index (index)}
		{#if !brief}<h2>{day}</h2>{/if}
		<ol>
			{#each lines as line, index (index)}
				{const name = $derived(line.extension && nameOf(line.extension))}
				<li>
					<time datetime={new Date(line.at_ms).toISOString()}>{second(line.at_ms)}</time>
					<span class="text">
						{#if LEVELS[line.level]}
							<strong class={['level', line.level]}>{LEVELS[line.level]}</strong>
						{/if}
						{#if name}<strong>{name}</strong>{/if}
						{line.text}
					</span>
				</li>
			{/each}
		</ol>
	{/each}
</div>

<style>
	.log {
		max-height: 65dvh;
		padding: 0 var(--space-4) var(--space-4);
		border-radius: var(--radius-large);
		overflow-y: auto;
		overscroll-behavior: contain;
		background: var(--paper);
		box-shadow: var(--raised);
		font-size: var(--text-s);
	}

	.brief {
		max-height: 18rem;
		padding-block: var(--space-2);
		border-radius: var(--radius);
		background: var(--floor);
		color: var(--on-floor);
		box-shadow: none;
	}

	h2 {
		position: sticky;
		top: 0;
		margin: 0;
		padding: var(--space-3) 0 var(--space-2);
		background: var(--paper);
		font-size: var(--text-s);
		font-weight: var(--strong);
	}

	h2::first-letter {
		text-transform: uppercase;
	}

	/* Les heures n'ont pas toutes la même largeur : la liste aligne les messages. */
	ol {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr);
		column-gap: var(--space-3);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	li {
		display: grid;
		grid-column: 1 / -1;
		grid-template-columns: subgrid;
		padding: var(--space-1) 0;
		border-top: var(--hairline) solid var(--edge);
	}

	.brief li:first-child {
		border-top: 0;
	}

	time {
		font-variant-numeric: tabular-nums;
	}

	.text {
		overflow-wrap: anywhere;
	}

	.level {
		padding: 0 var(--space-2);
		border-radius: var(--space-2);
		background: var(--light);
		color: var(--on-light);
	}

	.level.error {
		background: var(--alarm);
		color: var(--on-alarm);
	}
</style>
