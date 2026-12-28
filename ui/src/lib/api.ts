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

/** Au-delà, le réseau est sans doute coupé. */
const PATIENCE = 10_000;

/** Lit une réponse du serveur. */
export async function read<T>(path: string): Promise<T> {
	const response = await fetch(`/api/v1/${path}`, { signal: AbortSignal.timeout(PATIENCE) });
	if (!response.ok) throw new Error(`${path} : ${response.status}`);
	return (await response.json()) as T;
}
