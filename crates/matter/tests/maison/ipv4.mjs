// Matter exige IPv6, absent de beaucoup de conteneurs. Pour l'essai, les prises
// IPv6 ne font rien et tout passe par IPv4, sur cette seule machine.
import dgram from 'node:dgram';
import { syncBuiltinESMExports } from 'node:module';
import os from 'node:os';

// Une adresse IPv6 annoncée serait essayée d'abord, et attendue longtemps pour rien.
const interfaces = os.networkInterfaces;
os.networkInterfaces = () =>
	Object.fromEntries(
		Object.entries(interfaces()).map(([name, addresses]) => [
			name,
			addresses.filter(({ family }) => family === 'IPv4')
		])
	);

const create = dgram.createSocket;
dgram.createSocket = (options, onMessage) => {
	const wanted = typeof options === 'string' ? { type: options } : options;
	if (wanted.type !== 'udp6') return create(wanted, onMessage);
	const socket = create('udp4', onMessage);
	const bind = socket.bind.bind(socket);
	let port = 0;
	socket.bind = (asked, _host, done) => {
		port = asked || 20000 + Math.floor(Math.random() * 30000);
		return bind(0, '127.0.0.1', done);
	};
	socket.address = () => ({ address: '::', family: 'IPv6', port });
	socket.addMembership = socket.dropMembership = socket.setMulticastInterface = () => {};
	socket.send = (...args) => {
		const done = args.at(-1);
		if (typeof done === 'function') setImmediate(done, null, 0);
	};
	return socket;
};
syncBuiltinESMExports();
