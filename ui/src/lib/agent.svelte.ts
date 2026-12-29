import { createAgent, registerTools, type AgentAction } from '@ui-sdk/svelte/agent';

/** Un geste qu'un agent IA propose et qu'une personne doit accepter. */
interface Request {
	text: string;
	answer: (accepted: boolean) => void;
}

/**
 * Le pont entre l'interface et un agent IA : il lit les commandes montrées à l'écran
 * et les règle comme le ferait la personne, avec ses droits et jamais plus.
 *
 * `data-agent-confirm` marque ce qui attend un accord (ouvrir une serrure, effacer…),
 * `data-agent-hidden` ce qu'un agent ne voit pas (les comptes).
 */
export class Assistant {
	/** La demande montrée à la personne. */
	request = $state.raw<Request>();

	/** Ouvre le pont et rend de quoi le fermer. */
	open(): () => void {
		const agent = createAgent({ allow: (step, { signal }) => this.#allow(step, signal) });
		// Pour un agent qui exécute du code dans la page. Les accords s'y appliquent aussi.
		Object.assign(window, { agent });
		// Pour l'agent du navigateur (WebMCP). L'accord a déjà été demandé par le pont.
		const unregister = registerTools(agent, { allow: () => true });
		return () => {
			unregister();
			Reflect.deleteProperty(window, 'agent');
			this.answer(false);
		};
	}

	answer(accepted: boolean) {
		this.request?.answer(accepted);
	}

	#allow({ confirm }: AgentAction, signal: AbortSignal): boolean | Promise<boolean> {
		if (!confirm) return true;
		// Une seule demande à la fois : la nouvelle remplace la précédente, qui est refusée.
		this.answer(false);
		return new Promise((resolve) => {
			const request: Request = {
				text: confirm,
				answer: (accepted) => {
					if (this.request === request) this.request = undefined;
					resolve(accepted);
				}
			};
			signal.addEventListener('abort', () => request.answer(false), { once: true });
			this.request = request;
		});
	}
}
