// Écrit les licences des logiciels compilés dans Genkano : celles du serveur,
// des extensions livrées et de l'interface. Usage : node installer/notices.mjs CIBLE
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const LICENSE = /^(licen[cs]e|copying|copyright|notice|unlicense|ofl)/i;
/** Ce que l'interface contient. Le reste ne sert qu'à la compiler. */
const INTERFACE = ['@fontsource-variable/lexend', '@sveltejs/kit', '@ui-sdk/core', '@ui-sdk/svelte', 'svelte'];
const SHIPPED = ['zigbee', 'matter', 'esphome', 'automation', 'energy', 'history', 'cloudflare'];

/** Les paquets Rust dont dépendent ces programmes, sans leurs outils de compilation. */
function crates(manifest, programs, target) {
	const args = ['metadata', '--locked', '--format-version', '1', '--filter-platform', target];
	const options = { cwd: root, maxBuffer: 256 * 1024 * 1024 };
	const { packages, resolve } = JSON.parse(execFileSync('cargo', [...args, '--manifest-path', manifest], options));
	const known = new Map(packages.map((found) => [found.id, found]));
	const nodes = new Map(resolve.nodes.map((node) => [node.id, node]));
	const waiting = packages.filter((found) => !found.source && programs.includes(found.name)).map(({ id }) => id);
	if (waiting.length !== programs.length) throw new Error(`programme introuvable dans ${manifest}`);
	const seen = new Set();
	while (waiting.length > 0) {
		const id = waiting.pop();
		if (seen.has(id)) continue;
		seen.add(id);
		for (const { pkg, dep_kinds } of nodes.get(id).deps) {
			if (dep_kinds.some(({ kind }) => kind === null)) waiting.push(pkg);
		}
	}
	const used = [...seen].map((id) => known.get(id)).filter(({ source }) => source);
	return used.map(({ name, version, license, repository, manifest_path }) => {
		return { name, version, license, address: repository, folder: dirname(manifest_path) };
	});
}

/** Les paquets npm de l'interface, avec tout ce dont ils dépendent. */
function scripts() {
	const waiting = INTERFACE.map((name) => [name, join(root, 'ui')]);
	const seen = new Map();
	while (waiting.length > 0) {
		const [name, from] = waiting.pop();
		let place = from;
		while (!existsSync(join(place, 'node_modules', name, 'package.json'))) {
			if (place === dirname(place)) throw new Error(`paquet npm introuvable : ${name}`);
			place = dirname(place);
		}
		const folder = join(place, 'node_modules', name);
		if (seen.has(folder)) continue;
		const about = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
		const address = `https://www.npmjs.com/package/${name}`;
		seen.set(folder, { name, version: about.version, license: about.license, address, folder });
		for (const next of Object.keys(about.dependencies ?? {})) waiting.push([next, folder]);
	}
	return [...seen.values()];
}

const target = process.argv[2];
if (!target) throw new Error('Usage : node installer/notices.mjs CIBLE');
const found = new Map();
for (const used of [
	...crates('Cargo.toml', ['genkano-server'], target),
	...crates('extensions/Cargo.toml', SHIPPED, 'wasm32-wasip2'),
	...scripts()
]) {
	if (!used.license) throw new Error(`licence inconnue : ${used.name}`);
	found.set(`${used.name} ${used.version}`, used);
}

const texts = new Map();
const lines = [];
for (const [title, { license, address, folder }] of [...found].sort(([a], [b]) => (a < b ? -1 : 1))) {
	const files = readdirSync(folder, { withFileTypes: true }).filter((file) => file.isFile() && LICENSE.test(file.name));
	// Le même texte ne s'écrit qu'une fois, avec un numéro.
	const numbers = files.map(({ name }) => {
		const text = readFileSync(join(folder, name), 'utf8').replaceAll('\r\n', '\n').trim();
		if (!texts.has(text)) texts.set(text, texts.size + 1);
		return texts.get(text);
	});
	// Sans texte à lui, le paquet suit le texte habituel de sa licence, présent plus bas.
	const where = numbers.length > 0 ? `textes ${numbers.sort((a, b) => a - b).join(', ')}` : 'sans texte joint';
	lines.push(`${title}\n    ${license} ; ${where}\n    ${address ?? `https://crates.io/crates/${title.split(' ')[0]}`}`);
}

console.log(`Logiciels compris dans Genkano

Genkano contient les logiciels ci-dessous, chacun sous sa licence. Leur code
source est à l'adresse indiquée. Il contient aussi la bibliothèque standard de Rust
(MIT ou Apache 2.0, https://www.rust-lang.org) et, sous Linux, musl (MIT,
https://musl.libc.org). Un paquet « sans texte joint » suit le texte habituel de
sa licence, qui figure parmi les textes de ce fichier.

${lines.join('\n\n')}
`);
for (const [text, number] of texts) console.log(`${'='.repeat(80)}\nTexte ${number}\n${'='.repeat(80)}\n\n${text}\n`);
