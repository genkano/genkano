import { t } from './i18n';
import { said } from './i18n/phrases';

/** L'état d'une connexion à laquelle il manque le code du téléphone. */
const CODE_NEEDED = 428;
/** Le serveur attend encore quelqu'un. */
const WAITING = 202;
/** C'est fait, sans rien à ajouter. */
const NOTHING = 204;

type Method = 'POST' | 'PUT' | 'DELETE';

/** Envoie une demande au serveur. Rend le problème à montrer, ou `null`. */
export const request = async (method: Method, path: string, body?: unknown) =>
	(await send(method, path, body)).problem;

/** La personne a-t-elle balayé le code QR ? `waiting` : pas encore. */
export async function scanned(path: string) {
	const { problem, status } = await send('PUT', path, { waiting: true });
	return { problem, waiting: status === WAITING };
}

/** Ouvre une session. Hors de la maison, le serveur demande aussi un code. */
export async function signIn(name: string, password: string, code?: string) {
	const { problem, status } = await send('POST', 'session', { name, password, code });
	return { problem, needsCode: status === CODE_NEEDED };
}

async function send(
	method: Method,
	path: string,
	body: unknown
): Promise<{ problem: string | null; status?: number }> {
	try {
		const response = await fetch(`/api/v1/${path}`, {
			method,
			headers: { 'content-type': 'application/json' },
			body: body === undefined ? undefined : JSON.stringify(body)
		});
		const { ok, status } = response;
		if (ok) return { problem: null, status };
		const problem = said(await response.text()) || t('Le serveur a refusé la demande.');
		return { problem, status };
	} catch {
		return { problem: t('Le serveur ne répond pas. Rien n’est enregistré.') };
	}
}

/**
 * Pose une question au serveur. Rend sa réponse, ou le problème à montrer. Le type
 * admet `undefined` quand le serveur peut n'avoir rien à dire.
 */
export async function ask<T>(
	path: string,
	body: unknown,
	patience = PATIENCE
): Promise<{ answer: T } | { problem: string }> {
	try {
		const response = await fetch(`/api/v1/${path}`, {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify(body),
			signal: AbortSignal.timeout(patience)
		});
		if (response.status === NOTHING) return { answer: undefined as T };
		if (response.ok) return { answer: (await response.json()) as T };
		return { problem: said(await response.text()) || t('Le serveur a refusé la demande.') };
	} catch {
		return { problem: t('Le serveur ne répond pas.') };
	}
}

/** Au-delà, le réseau est sans doute coupé. */
const PATIENCE = 10_000;
/** Un service en ligne est parfois lent à relier un compte : le serveur l'attend 30 secondes. */
export const SERVICE_PATIENCE = 40_000;

/** La maison n'est pas prête pour cette demande, et dit ce qui manque. */
export class Refused extends Error {}

/** Lit une réponse du serveur. */
export async function read<T>(path: string, patience = PATIENCE): Promise<T> {
	const response = await fetch(`/api/v1/${path}`, { signal: AbortSignal.timeout(patience) });
	if (response.status === 409) throw new Refused(said(await response.text()));
	if (!response.ok) throw new Error(`${path} : ${response.status}`);
	return (await response.json()) as T;
}

/** Envoie un fichier, peut-être gros, sur un réseau peut-être lent. */
export async function upload(path: string, file: Blob): Promise<string | null> {
	try {
		const response = await fetch(`/api/v1/${path}`, {
			method: 'POST',
			headers: { 'content-type': 'application/octet-stream' },
			body: file
		});
		if (response.ok) return null;
		return said(await response.text()) || t('Le serveur a refusé ce fichier.');
	} catch {
		return t('Le fichier n’a pas pu être envoyé.');
	}
}
