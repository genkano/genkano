/** Envoie une demande au serveur. Rend le problème à montrer, ou `null`. */
export async function request(
	method: 'POST' | 'PUT' | 'DELETE',
	path: string,
	body?: unknown
): Promise<string | null> {
	try {
		const response = await fetch(`/api/v1/${path}`, {
			method,
			headers: { 'content-type': 'application/json' },
			body: body === undefined ? undefined : JSON.stringify(body)
		});
		if (response.ok) return null;
		return (await response.text()) || 'Le serveur a refusé la demande.';
	} catch {
		return 'Le serveur ne répond pas. Rien n’est enregistré.';
	}
}

/** Pose une question au serveur. Rend sa réponse, ou le problème à montrer. */
export async function ask<T>(
	path: string,
	body: unknown
): Promise<{ answer: T } | { problem: string }> {
	try {
		const response = await fetch(`/api/v1/${path}`, {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify(body),
			signal: AbortSignal.timeout(PATIENCE)
		});
		if (response.ok) return { answer: (await response.json()) as T };
		return { problem: (await response.text()) || 'Le serveur a refusé la demande.' };
	} catch {
		return { problem: 'Le serveur ne répond pas.' };
	}
}

/** Au-delà, le réseau est sans doute coupé. */
const PATIENCE = 10_000;

/** Lit une réponse du serveur. */
export async function read<T>(path: string): Promise<T> {
	const response = await fetch(`/api/v1/${path}`, { signal: AbortSignal.timeout(PATIENCE) });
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
		return (await response.text()) || 'Le serveur a refusé ce fichier.';
	} catch {
		return 'Le fichier n’a pas pu être envoyé.';
	}
}
