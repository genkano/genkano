import { t } from './i18n';
import { said } from './i18n/phrases';
import type { CameraMessage } from './model';

/** Temps laissé à la caméra pour montrer sa première image. Sur piles, elle se réveille d'abord. */
const PATIENCE = 45_000;
/** Une attente plus longue mérite une explication. */
const SLOW = 5_000;

/** Le serveur donne une raison sans majuscule ni point. */
const sentence = (text: string) => `${text.charAt(0).toUpperCase()}${text.slice(1)}.`;

/** Regarde une caméra en direct, d'elle à ce navigateur (WebRTC). */
export class Viewer {
	status = $state<'idle' | 'waiting' | 'playing'>('idle');
	problem = $state<string | null>(null);
	stream = $state.raw<MediaStream | null>(null);
	/** La caméra tarde à venir. */
	slow = $state(false);

	readonly #device: string;
	#socket: WebSocket | undefined;
	#peer: RTCPeerConnection | undefined;
	#timer: ReturnType<typeof setTimeout> | undefined;
	#slow: ReturnType<typeof setTimeout> | undefined;

	constructor(device: string) {
		this.#device = device;
	}

	start() {
		this.stop();
		this.problem = null;
		this.#slow = setTimeout(() => (this.slow = true), SLOW);
		this.#call();
	}

	/** Une caméra sur piles s'endort dès que personne ne la regarde. */
	stop() {
		this.#hang();
		this.status = 'idle';
	}

	/** La première image est arrivée. */
	shown() {
		if (this.status !== 'waiting') return;
		clearTimeout(this.#timer);
		this.status = 'playing';
	}

	#hang() {
		clearTimeout(this.#timer);
		clearTimeout(this.#slow);
		this.slow = false;
		if (this.#socket) {
			this.#socket.onmessage = null;
			this.#socket.onclose = null;
			this.#socket.close();
		}
		this.#peer?.close();
		this.#socket = undefined;
		this.#peer = undefined;
		this.stream = null;
	}

	#fail(reason: string) {
		this.stop();
		this.problem = reason;
	}

	#call() {
		this.status = 'waiting';
		const socket = new WebSocket(`/api/v1/devices/${encodeURIComponent(this.#device)}/live`);
		this.#socket = socket;
		let answered = false;
		const silent = () => this.#fail(t('La caméra ne répond pas. Réessaie dans un instant.'));
		socket.onclose = () => {
			// Une fois présentés, la caméra et le navigateur se passent de Genkano.
			if (!answered) silent();
		};
		/** Les chemins de la caméra, arrivés avant sa réponse. */
		const early: RTCIceCandidateInit[] = [];
		const say = (message: object) => {
			if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message));
		};
		const hear = async (message: CameraMessage) => {
			switch (message.type) {
				case 'ready': {
					this.#timer = setTimeout(silent, PATIENCE);
					const peer = new RTCPeerConnection({ iceServers: message.ice_servers });
					this.#peer = peer;
					peer.addTransceiver('video', { direction: 'recvonly' });
					peer.addTransceiver('audio', { direction: 'recvonly' });
					const stream = new MediaStream();
					peer.ontrack = ({ track }) => {
						stream.addTrack(track);
						this.stream = stream;
					};
					peer.onicecandidate = ({ candidate }) => {
						if (candidate?.candidate) say({ type: 'candidate', candidate });
					};
					peer.onconnectionstatechange = () => {
						if (peer.connectionState === 'failed') {
							this.#fail(t('La liaison avec la caméra s’est coupée.'));
						}
					};
					await peer.setLocalDescription();
					say({ type: 'offer', sdp: peer.localDescription?.sdp });
					return;
				}
				case 'answer':
					answered = true;
					await this.#peer?.setRemoteDescription({ type: 'answer', sdp: message.sdp });
					await Promise.all(early.splice(0).map((one) => this.#peer?.addIceCandidate(one)));
					return;
				case 'candidate':
					if (this.#peer?.remoteDescription) await this.#peer.addIceCandidate(message.candidate);
					else early.push(message.candidate);
					return;
				case 'failed':
					this.#fail(sentence(said(message.reason)));
			}
		};
		socket.onmessage = ({ data }) => {
			hear(JSON.parse(data) as CameraMessage).catch(() => {
				// Un essai plus récent a déjà remplacé celui-ci.
				if (this.#socket === socket) {
					this.#fail(t('Ce navigateur ne sait pas montrer l’image de cette caméra.'));
				}
			});
		};
	}
}
