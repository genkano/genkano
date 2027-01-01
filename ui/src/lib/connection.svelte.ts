import { createContext } from 'svelte';
import { read, request } from './api';
import { brought } from './i18n/brought.svelte';
import { lampsOf } from './lighting';
import { apply, emptyHome, reachable } from './live';
import type {
	Board,
	Command,
	Numbered,
	Plan,
	Reading,
	ServerMessage,
	Session,
	Theme
} from './model';

const FIRST_RETRY = 500;
const LONGEST_RETRY = 10_000;
/** Le serveur parle au moins toutes les dix secondes. Au-delà, le réseau est coupé. */
const SILENCE = 25_000;

/** La connexion au serveur. Elle se rétablit seule tant que la page est ouverte. */
export class Connection {
	live = $state(emptyHome());
	/** Un thème à l'essai, montré sur cet écran seulement. */
	draft = $state.raw<Theme | null>(null);
	/** Les tableaux de bord de la personne et ceux de la maison. */
	boards = $state.raw<Numbered<Board>[]>();
	/** `connecting` avant la première réponse, `lost` après une coupure. */
	status = $state<'connecting' | 'open' | 'lost'>('connecting');

	/** Inconnue avant la première réponse du serveur. */
	session = $state.raw<Session>();

	/** La personne doit d'abord se connecter ou créer le premier compte. */
	locked = $derived(this.session?.status === 'setup' || this.session?.status === 'signed_out');

	account = $derived(this.session?.status === 'signed_in' ? this.session.account : null);

	/** La maison simulée n'a pas de compte : tout y est permis. */
	admin = $derived(this.session?.status === 'open' || this.account?.role === 'admin');

	/** Les commandes peuvent partir. */
	ready = $derived(this.status === 'open' && reachable(this.live));

	#socket: WebSocket | undefined;
	#timer: ReturnType<typeof setTimeout> | undefined;
	#watchdog: ReturnType<typeof setTimeout> | undefined;
	#retry = FIRST_RETRY;

	/** Change à chaque ouverture ou fermeture : une réponse tardive est ignorée. */
	#attempt = 0;

	/** Ouvre la connexion et rend de quoi la fermer. */
	open(): () => void {
		void this.#start();
		return () => this.#close();
	}

	/** Reprend tout après une connexion ou une déconnexion de la personne. */
	async restart() {
		this.#close();
		this.#retry = FIRST_RETRY;
		await this.#start();
	}

	async #start() {
		const attempt = ++this.#attempt;
		try {
			const session = await read<Session>('session');
			if (attempt !== this.#attempt) return;
			this.session = session;
		} catch {
			if (attempt === this.#attempt) this.#lose();
			return;
		}
		if (this.locked) {
			this.live = emptyHome();
			this.boards = undefined;
			this.status = 'connecting';
			return;
		}
		const socket = new WebSocket('/api/v1/live');
		this.#socket = socket;
		brought.forget();
		this.#listen();
		socket.onmessage = ({ data }) => {
			this.#listen();
			const message = JSON.parse(data) as ServerMessage;
			apply(this.live, message);
			if ('phrases' in message) void brought.follow(message.phrases, read<Record<string, string>>);
			this.status = 'open';
			this.#retry = FIRST_RETRY;
		};
		socket.onclose = () => this.#lose();
	}

	/** Attend le prochain message. Un réseau coupé ne ferme pas la connexion de lui-même. */
	#listen() {
		clearTimeout(this.#watchdog);
		this.#watchdog = setTimeout(() => {
			this.#drop();
			this.#lose();
		}, SILENCE);
	}

	#drop() {
		clearTimeout(this.#watchdog);
		if (!this.#socket) return;
		this.#socket.onmessage = null;
		this.#socket.onclose = null;
		this.#socket.close();
	}

	#lose() {
		clearTimeout(this.#watchdog);
		this.status = 'lost';
		this.#timer = setTimeout(() => void this.#start(), this.#retry);
		this.#retry = Math.min(this.#retry * 2, LONGEST_RETRY);
	}

	/** Envoie une commande et oublie le problème précédent. */
	send(device: string, command: Command) {
		this.#ask({ device, ...command });
	}

	/** Change un réglage décrit par une extension. Un bouton n'a pas de valeur. */
	adjust(device: string, control: string, value?: Reading) {
		this.#ask({ device, control, value });
	}

	#ask(request: object) {
		if (!this.ready) return;
		this.live.problem = null;
		this.#socket?.send(JSON.stringify(request));
	}

	/** Allume ou éteint un appareil. */
	power(device: string, on: boolean) {
		this.send(device, { command: 'set_power', value: on });
	}

	/** Allume ou éteint toutes les lampes d'une pièce. */
	light(room: string, on: boolean) {
		for (const lamp of lampsOf(this.live)) {
			if (lamp.room === room && lamp.available && lamp.on !== on) this.power(lamp.id, on);
		}
	}

	/** Relit les tableaux. Sans réponse, les derniers connus restent. */
	async loadBoards() {
		try {
			this.boards = await read<Numbered<Board>[]>('boards');
		} catch {
			// La coupure est déjà annoncée, et la reconnexion les relira.
		}
	}

	/** Enregistre un plan dessiné à partir de `revision`. Rend le problème à montrer, ou `null`. */
	savePlan(revision: number, plan: Plan): Promise<string | null> {
		return request('PUT', 'plan', { revision, ...plan });
	}

	#close() {
		this.#attempt++;
		clearTimeout(this.#timer);
		this.#drop();
	}
}

/** La connexion ouverte par la page racine, partagée par tous les écrans. */
export const [getConnection, setConnection] = createContext<Connection>();
