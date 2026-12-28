// Une clé Zigbee simulée, à la puce Silicon Labs, dont le micrologiciel est trop ancien.
// Elle répond au protocole ASH, juste assez pour annoncer la version 8 d'EZSP (EmberZNet 6.10).
const net = require("node:net");

const FLAG = 0x7e;
const ESCAPE = 0x7d;
const RESERVED = [FLAG, ESCAPE, 0x11, 0x13, 0x18, 0x1a];

function crc(bytes) {
    let value = 0xffff;
    for (const byte of bytes) {
        value ^= byte << 8;
        for (let bit = 0; bit < 8; bit++) value = ((value << 1) ^ (value & 0x8000 ? 0x1021 : 0)) & 0xffff;
    }
    return [value >> 8, value & 0xff];
}

function frame(bytes) {
    const escaped = [...bytes, ...crc(bytes)].flatMap((byte) => (RESERVED.includes(byte) ? [ESCAPE, byte ^ 0x20] : [byte]));
    return Buffer.from([...escaped, FLAG]);
}

// Les données sont mélangées avec une suite connue des deux côtés.
function scramble(bytes) {
    let seed = 0x42;
    return bytes.map((byte) => {
        const mixed = byte ^ seed;
        seed = seed & 1 ? (seed >> 1) ^ 0xb8 : seed >> 1;
        return mixed;
    });
}

const server = net.createServer((socket) => {
    let received = [];
    let escaping = false;
    let sent = 0;
    socket.on("error", () => {});
    socket.on("data", (data) => {
        for (const byte of data) {
            if (byte === 0x1a) received = [];
            else if (byte === ESCAPE) escaping = true;
            else if (byte !== FLAG) {
                received.push(escaping ? byte ^ 0x20 : byte);
                escaping = false;
            } else {
                const [control, ...body] = received.slice(0, -2);
                received = [];
                if (control === 0xc0) {
                    sent = 0;
                    socket.write(frame([0xc1, 0x02, 0x0b]));
                } else if (control !== undefined && control < 0x80) {
                    const next = ((control >> 4) + 1) & 7;
                    const [sequence] = scramble(body);
                    socket.write(frame([(sent << 4) | next, ...scramble([sequence, 0x80, 0x00, 8, 2, 0xa0, 0x6a])]));
                    sent = (sent + 1) & 7;
                }
            }
        }
    });
});
server.listen(Number(process.argv[2]), "127.0.0.1");
