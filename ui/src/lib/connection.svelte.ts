import { createContext } from 'svelte';
import { apply, emptyHome } from './live';
import type { Command, Plan, ServerMessage } from './model';

const FIRST_RETRY = 500;
const LONGEST_RETRY = 10_000;

/** La connexion au serveur. Elle se rétablit seule tant que la page est ouverte. */
export class Connection {
	live = $state(emptyHome());
	/** `connecting` avant la première réponse, `lost` après une coupure. */
	status = $state<'connecting' | 'open' | 'lost'>('connecting');

	/** Les commandes peuvent partir. */
	ready = $derived(this.status === 'open' && this.live.online);

	#socket: WebSocket | undefined;
	#timer: ReturnType<typeof setTimeout> | undefined;
	#retry = FIRST_RETRY;

	/** Ouvre la connexion et rend de quoi la fermer. */
	open(): () => void {
		const socket = new WebSocket('/api/v1/live');
		this.#socket = socket;
		socket.onmessage = ({ data }) => {
			apply(this.live, JSON.parse(data) as ServerMessage);
			this.status = 'open';
			this.#retry = FIRST_RETRY;
		};
		socket.onclose = () => {
			this.status = 'lost';
			this.#timer = setTimeout(() => this.open(), this.#retry);
			this.#retry = Math.min(this.#retry * 2, LONGEST_RETRY);
		};
		return () => this.#close();
	}

	/** Envoie une commande et oublie le problème précédent. */
	send(device: string, command: Command) {
		if (!this.ready) return;
		this.live.problem = null;
		this.#socket?.send(JSON.stringify({ device, ...command }));
	}

	/** Allume ou éteint un appareil. */
	power(device: string, on: boolean) {
		this.send(device, { command: 'set_power', value: on });
	}

	/** Enregistre un plan dessiné à partir de `revision`. Rend le problème à montrer, ou `null`. */
	async savePlan(revision: number, plan: Plan): Promise<string | null> {
		try {
			const response = await fetch('/api/v1/plan', {
				method: 'PUT',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({ revision, ...plan })
			});
			return response.ok ? null : await response.text();
		} catch {
			return 'Le serveur ne répond pas. Le plan n’est pas enregistré.';
		}
	}

	#close() {
		clearTimeout(this.#timer);
		if (this.#socket) {
			this.#socket.onclose = null;
			this.#socket.close();
		}
	}
}

/** La connexion ouverte par la page racine, partagée par tous les écrans. */
export const [getConnection, setConnection] = createContext<Connection>();
