<script lang="ts">
	import { read, request } from '#lib/api.ts';
	import Button from '#lib/components/Button.svelte';
	import Field from '#lib/components/Field.svelte';
	import Form from '#lib/components/Form.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import { getConnection } from '#lib/connection.svelte.ts';
	import type { Account, Role } from '#lib/model.ts';

	const ROLES: { role: Role; name: string; can: string }[] = [
		{ role: 'member', name: 'Membre', can: 'Pilote la maison.' },
		{ role: 'admin', name: 'Administrateur', can: 'Dessine aussi le plan et gère les comptes.' }
	];

	const connection = getConnection();
	const { account, admin } = $derived(connection);

	let accounts = $state.raw<Account[]>([]);
	/** Le compte dont la suppression attend une confirmation. */
	let leaving = $state<number>();
	let problem = $state<string | null>(null);

	let current = $state('');
	let next = $state('');
	let changed = $state(false);

	let name = $state('');
	let password = $state('');
	let role = $state<Role>('member');

	$effect(() => {
		if (account && admin) void load();
	});

	async function load() {
		try {
			accounts = await read<Account[]>('accounts');
			problem = null;
		} catch {
			problem = 'La liste des comptes n’a pas pu être lue.';
		}
	}

	async function add() {
		const refused = await request('POST', 'accounts', { name, password, role });
		if (refused) return refused;
		name = password = '';
		role = 'member';
		await load();
		return null;
	}

	async function remove(id: number) {
		leaving = undefined;
		const refused = await request('DELETE', `accounts/${id}`);
		await load();
		problem ??= refused;
	}

	async function changePassword() {
		changed = false;
		const refused = await request('PUT', 'password', { current, new: next });
		if (refused) return refused;
		current = next = '';
		changed = true;
		return null;
	}

	async function signOut() {
		problem = await request('DELETE', 'session');
		if (!problem) await connection.restart();
	}
</script>

<svelte:head><title>Comptes · Rusty Home</title></svelte:head>

<main>
	<header>
		<a href="/" aria-label="Retour à la maison"><Icon name="back" /></a>
		<h1>Comptes</h1>
	</header>

	{#if problem}<p role="alert">{problem}</p>{/if}

	{#if account}
		{#if admin}
			<section>
				<h2>Personnes de la maison</h2>
				<ul>
					{#each accounts as { id, name, role } (id)}
						<li>
							<div>
								<strong>{name}</strong>
								<span>
									{ROLES.find((known) => known.role === role)?.name}{id === account.id
										? ', c’est toi'
										: ''}
								</span>
							</div>
							{#if leaving === id}
								<Button onclick={() => remove(id)}>Supprimer {name}</Button>
								<Button variant="outlined" onclick={() => (leaving = undefined)}>Garder</Button>
							{:else if id !== account.id}
								<Button
									variant="outlined"
									aria-label="Supprimer {name}"
									onclick={() => (leaving = id)}
								>
									Supprimer
								</Button>
							{/if}
						</li>
					{/each}
				</ul>
			</section>

			<section>
				<h2>Ajouter une personne</h2>
				<Form action="Ajouter" onsubmit={add}>
					<Field label="Nom" autocomplete="off" maxlength={50} bind:value={name} />
					<Field
						label="Mot de passe"
						type="password"
						hint="Au moins 8 caractères. La personne pourra le changer."
						minlength={8}
						autocomplete="new-password"
						bind:value={password}
					/>
					<fieldset>
						<legend>Rôle</legend>
						{#each ROLES as { role: value, name, can } (value)}
							<label>
								<input type="radio" name="role" {value} bind:group={role} />
								<span><strong>{name}</strong> {can}</span>
							</label>
						{/each}
					</fieldset>
				</Form>
			</section>
		{/if}

		<section>
			<h2>Mon mot de passe</h2>
			<Form action="Changer le mot de passe" onsubmit={changePassword}>
				<Field
					label="Mot de passe actuel"
					type="password"
					autocomplete="current-password"
					bind:value={current}
				/>
				<Field
					label="Nouveau mot de passe"
					type="password"
					hint="Au moins 8 caractères. Tes autres appareils devront se reconnecter."
					minlength={8}
					autocomplete="new-password"
					bind:value={next}
				/>
			</Form>
			<p class="done" role="status">{changed ? 'Mot de passe changé.' : ''}</p>
		</section>

		<section>
			<h2>{account.name}</h2>
			<Button variant="outlined" onclick={signOut}>Me déconnecter</Button>
		</section>
	{:else if connection.session?.status === 'open'}
		<p>La maison simulée n’a pas de compte. Ils apparaissent avec de vrais appareils.</p>
	{/if}
</main>

<style>
	main {
		display: grid;
		gap: var(--space-6);
		max-width: 36rem;
		margin-inline: auto;
		padding: var(--space-5);
	}

	header {
		display: flex;
		align-items: center;
		gap: var(--space-3);
	}

	header a {
		display: grid;
		width: var(--touch);
		height: var(--touch);
		margin-left: calc(-1 * var(--space-3));
		place-items: center;
	}

	h2 {
		margin-bottom: var(--space-3);
		font-size: var(--text-l);
		font-weight: var(--strong);
	}

	ul {
		margin: 0;
		padding: 0;
		border-top: var(--line) solid var(--wall);
		list-style: none;
	}

	li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--space-2);
		padding-block: var(--space-3);
		border-bottom: var(--line) solid var(--wall);
	}

	li div {
		flex: 1 1 10rem;
		overflow-wrap: anywhere;
	}

	li span {
		display: block;
		font-size: var(--text-s);
	}

	fieldset {
		display: grid;
		margin: 0;
		padding: 0;
		border: 0;
	}

	legend {
		padding: 0;
		font-weight: var(--strong);
	}

	label {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		min-height: var(--touch);
		cursor: pointer;
	}

	input {
		width: 1.25rem;
		height: 1.25rem;
		margin: 0;
		accent-color: var(--action);
	}

	[role='alert'],
	.done {
		font-weight: var(--strong);
	}

	.done:not(:empty) {
		margin-top: var(--space-3);
	}
</style>
