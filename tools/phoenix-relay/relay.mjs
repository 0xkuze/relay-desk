import { randomBytes, createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { createSocket } from 'node:dgram';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createConnection, isIPv4 } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { connect as tlsConnect } from 'node:tls';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const project = dirname(fileURLToPath(import.meta.url));
const method = '2022-blake3-aes-256-gcm';
const loopback = '127.0.0.1';
const resolver = '1.1.1.1';
const ipCheck = 'www.cloudflare.com';
const json = (data) => JSON.stringify(data, null, 2) + '\n';
const readJson = async (path) => JSON.parse(await readFile(path, 'utf8'));

function port(value, label) {
  const parsed = Number(value);
  if (!/^\d+$/.test(String(value)) || !Number.isInteger(parsed) || parsed < 1024 || parsed > 65535) {
    throw new Error(label + ' debe estar entre 1024 y 65535.');
  }
  return parsed;
}

export function publicIpv4(value) {
  if (!isIPv4(value)) throw new Error('Indica una IPv4 pública literal.');
  const [a, b, c] = value.split('.').map(Number);
  const reserved = a === 0 || a === 10 || a === 127 || a >= 224 ||
    (a === 100 && b >= 64 && b <= 127) || (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) || (a === 192 && (b === 168 || (b === 0 && c <= 2))) ||
    (a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100))) ||
    (a === 203 && b === 0 && c === 113);
  if (reserved) throw new Error('Indica una IPv4 pública enrutable.');
  return value;
}

function checkedRun(program, args, options = {}) {
  const result = spawnSync(program, args, { stdio: 'inherit', ...options });
  if (result.error || result.status !== 0) throw new Error(program + ' falló.');
  return result.stdout;
}

function restrictWindowsDirectory(path) {
  const identity = checkedRun('whoami.exe', ['/user', '/fo', 'csv', '/nh'], { encoding: 'utf8', stdio: 'pipe' });
  const sid = identity.match(/S-1-[\d-]+/i)?.[0];
  if (!sid) throw new Error('Windows no devolvió el SID de usuario.');
  checkedRun('icacls.exe', [path, '/inheritance:r', '/grant:r', '*' + sid + ':(OI)(CI)F', '*S-1-5-18:(OI)(CI)F'],
    { stdio: 'pipe' });
}

export function makeConfigs(server, clientIp, serverPort, localPort, password) {
  publicIpv4(server);
  publicIpv4(clientIp);
  const shared = { server, server_port: port(serverPort, 'Puerto remoto'), password, method, mode: 'tcp_and_udp', no_delay: true };
  return {
    // Bind IPv4 on the guest even when the cloud provider NATs its public IP.
    server: { ...shared, server: '0.0.0.0' },
    client: { ...shared, locals: [{ protocol: 'socks', local_address: loopback, local_port: port(localPort, 'Puerto local'), mode: 'tcp_and_udp' }] },
    acl: '[reject_all]\n[white_list]\n' + clientIp + '/32\n\n[outbound_block_list]\n' +
      ['0.0.0.0/8', '10.0.0.0/8', '100.64.0.0/10', '127.0.0.0/8', '169.254.0.0/16',
        '172.16.0.0/12', '192.168.0.0/16', '224.0.0.0/4', '240.0.0.0/4',
        server + '/32', '::/128', '::1/128', 'fc00::/7', 'fe80::/10', 'ff00::/8',
        '::ffff:10.0.0.0/104', '::ffff:100.64.0.0/106', '::ffff:127.0.0.0/104',
        '::ffff:169.254.0.0/112', '::ffff:172.16.0.0/108', '::ffff:192.168.0.0/112'].join('\n') + '\n',
  };
}

export function makeLinuxConfig(client) {
  if (client.method !== method || client.mode !== 'tcp_and_udp' ||
      typeof client.password !== 'string' || !/^[A-Za-z0-9+/]{43}=$/.test(client.password)) {
    throw new Error('Configuración del relay incompleta.');
  }
  const server = publicIpv4(client.server);
  const relay = {
    type: 'shadowsocks', tag: 'relay', server, server_port: port(client.server_port, 'Puerto remoto'),
    method, password: client.password,
  };
  return {
    log: { level: 'warn' },
    dns: {
      servers: [{ type: 'https', tag: 'dns-over-relay', server: resolver, detour: 'relay' }],
      final: 'dns-over-relay', strategy: 'ipv4_only',
    },
    inbounds: [{
      type: 'tun', tag: 'app-tun', address: ['198.18.74.1/30'],
      mtu: 1350, auto_route: true, strict_route: true, dns_mode: 'disabled',
      interface_name: 'relaytun0', route_exclude_address: [server + '/32'],
    }],
    outbounds: [relay],
    route: { default_interface: 'tap0', rules: [{ action: 'hijack-dns', port: 53 }], final: 'relay' },
  };
}

async function fetchBinary(tool, dest) {
  const releases = await readJson(join(project, 'releases.json'));
  const suite = tool === 'sing-box' ? 'sing-box' : 'shadowsocks';
  const release = releases[suite];
  const asset = release.assets[process.platform + '-' + process.arch];
  if (!asset) throw new Error('No hay binario fijado para esta arquitectura.');
  const [file, sha256] = asset;
  const work = await mkdtemp(join(tmpdir(), 'phoenix-fetch-'));
  const exe = tool + (process.platform === 'win32' ? '.exe' : '');
  try {
    const response = await fetch('https://github.com/' + release.repo + '/releases/download/' + release.tag + '/' + file,
      { signal: AbortSignal.timeout(90000) });
    if (!response.ok) throw new Error('Descarga fallida (HTTP ' + response.status + ').');
    const contents = Buffer.from(await response.arrayBuffer());
    if (createHash('sha256').update(contents).digest('hex') !== sha256) throw new Error('SHA-256 incorrecto.');
    const archive = join(work, file);
    await writeFile(archive, contents, { mode: 0o600 });
    const member = suite === 'sing-box' ? file.replace(/\.(?:zip|tar\.gz)$/, '') + '/' + exe : exe;
    checkedRun('tar', ['-xf', archive, '-C', work, member]);
    await mkdir(dest, { recursive: true });
    await writeFile(join(dest, exe), await readFile(join(work, member)), { flag: 'wx', mode: 0o755 });
    console.log(exe + ' verificado e instalado en ' + dest);
  } finally {
    await rm(work, { recursive: true, force: true });
  }
}

async function openTcp(host, destinationPort) {
  const socket = createConnection({ host, port: destinationPort, family: 4 });
  socket.setTimeout(7000, () => socket.destroy(new Error('Tiempo de espera TCP agotado.')));
  await new Promise((ok, fail) => {
    socket.once('connect', ok);
    socket.on('error', fail);
  });
  return socket;
}

async function readExactly(socket, length) {
  const ready = socket.read(length);
  if (ready) return ready;
  return new Promise((ok, fail) => {
    const cleanup = () => {
      socket.off('readable', read);
      socket.off('error', error);
      socket.off('close', close);
      socket.off('end', close);
    };
    const read = () => {
      const data = socket.read(length);
      if (data) { cleanup(); ok(data); }
    };
    const error = (err) => { cleanup(); fail(err); };
    const close = () => error(new Error('Respuesta SOCKS5 incompleta.'));
    socket.on('readable', read);
    socket.once('error', error);
    socket.once('close', close);
    socket.once('end', close);
    if (socket.destroyed || socket.readableEnded) close();
  });
}

async function requestSocks(localPort, command, address, destinationPort) {
  const socket = await openTcp(loopback, localPort);
  try {
    socket.write(Buffer.from([5, 1, 0]));
    const hello = await readExactly(socket, 2);
    if (!hello.equals(Buffer.from([5, 0]))) throw new Error('SOCKS5 local rechazó el saludo.');
    const target = isIPv4(address)
      ? Buffer.from([1, ...address.split('.').map(Number)])
      : Buffer.concat([Buffer.from([3, Buffer.byteLength(address)]), Buffer.from(address)]);
    const trailer = Buffer.alloc(2);
    trailer.writeUInt16BE(destinationPort);
    socket.write(Buffer.concat([Buffer.from([5, command, 0]), target, trailer]));
    const answer = await readExactly(socket, 4);
    if (answer[0] !== 5 || answer[1] !== 0) throw new Error('SOCKS5 rechazó la operación (' + answer[1] + ').');
    if (![1, 3, 4].includes(answer[3])) throw new Error('SOCKS5 devolvió un tipo de dirección inválido.');
    const addressLength = answer[3] === 1 ? 4 : answer[3] === 4 ? 16 : (await readExactly(socket, 1))[0];
    const endpoint = await readExactly(socket, addressLength + 2);
    return { socket, relay: [...endpoint.subarray(0, addressLength)].join('.'), port: endpoint.readUInt16BE(addressLength) };
  } catch (error) {
    socket.destroy();
    throw error;
  }
}

function tlsIp(socket) {
  return new Promise((ok, fail) => {
    const tls = tlsConnect({ socket, servername: ipCheck, rejectUnauthorized: true });
    let answer = '';
    tls.setTimeout(8000, () => tls.destroy(new Error('Tiempo de espera HTTPS agotado.')));
    tls.on('error', fail);
    tls.once('close', () => fail(new Error('La conexión HTTPS se cerró.')));
    tls.once('secureConnect', () => tls.write('GET /cdn-cgi/trace HTTP/1.1\r\nHost: ' + ipCheck + '\r\nConnection: close\r\n\r\n'));
    tls.setEncoding('utf8');
    tls.on('data', (part) => {
      answer += part;
      if (answer.length > 32000) tls.destroy(new Error('Respuesta HTTPS demasiado grande.'));
    });
    tls.once('end', () => {
      const status = answer.match(/^HTTP\/1\.[01] (\d{3})\b/)?.[1];
      const ip = answer.match(/^ip=([^\r\n]+)$/m)?.[1];
      if (status === '200' && ip) ok(ip);
      else fail(new Error('No se obtuvo la IP de salida HTTPS (' + (status ? 'HTTP ' + status : 'respuesta HTTP incompleta') + ').'));
    });
  });
}

function udpDns(proxy) {
  const question = Buffer.concat([randomBytes(2), Buffer.from([
    1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7, 101, 120, 97, 109, 112, 108, 101, 3, 99, 111, 109, 0, 0, 1, 0, 1,
  ])]);
  const socksHeader = Buffer.from([0, 0, 0, 1, 1, 1, 1, 1, 0, 53]);
  const packet = proxy ? Buffer.concat([socksHeader, question]) : question;
  const udp = createSocket('udp4');
  return new Promise((ok, fail) => {
    let settled = false;
    const timer = setTimeout(() => finish(new Error('UDP no recibió respuesta.')), 8500);
    function finish(error) {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      try { udp.close(); } catch (err) { if (err.code !== 'ERR_SOCKET_DGRAM_NOT_RUNNING') error ??= err; }
      if (error) fail(error); else ok();
    }
    udp.once('error', finish);
    udp.on('message', (data) => {
      if (proxy && !data.subarray(0, 10).equals(socksHeader)) return;
      const response = data.subarray(proxy ? 10 : 0);
      if (response.length >= 12 && response.readUInt16BE(0) === question.readUInt16BE(0) &&
          (response[2] & 128) && (response[3] & 15) === 0 && response.readUInt16BE(6) > 0) finish();
    });
    udp.connect(proxy ? proxy.port : 53, proxy ? loopback : resolver, () => udp.send(packet));
  });
}

async function doctor(client, direct, expectedIp) {
  const localPort = port(client.locals?.[0]?.local_port ?? 19052, 'Puerto local');
  const expected = publicIpv4(expectedIp ?? client.server);
  const tcp = direct ? await openTcp(ipCheck, 443) : (await requestSocks(localPort, 1, ipCheck, 443)).socket;
  try {
    if (await tlsIp(tcp) !== expected) throw new Error('HTTPS salió por una IP distinta a la VPS.');
    console.log('TCP OK · HTTPS salió por la VPS.');
  } finally { tcp.destroy(); }
  const proxy = direct ? null : await requestSocks(localPort, 3, '0.0.0.0', 0);
  try {
    if (proxy && !['0.0.0.0', loopback].includes(proxy.relay)) throw new Error('UDP devolvió un listener externo.');
    await udpDns(proxy);
    console.log('UDP OK · el resolver público respondió por la ruta configurada.');
  } finally { proxy?.socket.destroy(); }
}

async function checkDirectExit(client, expectedIp) {
  const expected = publicIpv4(expectedIp ?? client.server);
  const socket = await openTcp(ipCheck, 443);
  try {
    if (await tlsIp(socket) === expected) {
      throw new Error('El proceso externo salió por la misma IP que la VPS. Revisa el aislamiento desde el host.');
    }
    console.log('Aislamiento OK · este proceso externo salió por una IP distinta a la VPS.');
  } finally { socket.destroy(); }
}

async function main() {
  const [action, ...args] = process.argv.slice(2);
  const { values: v } = parseArgs({ args, options: {
    server: { type: 'string' }, 'client-ip': { type: 'string' }, 'server-port': { type: 'string', default: '18388' },
    'local-port': { type: 'string', default: '19052' }, dir: { type: 'string', default: 'private' },
    config: { type: 'string', default: 'private/client.json' }, tool: { type: 'string', default: 'sslocal' },
    bin: { type: 'string' }, direct: { type: 'boolean' }, 'expect-ip': { type: 'string' }, output: { type: 'string' },
  } });
  if (action === 'init') {
    const configs = makeConfigs(v.server, v['client-ip'], v['server-port'], v['local-port'], randomBytes(32).toString('base64'));
    const destination = resolve(v.dir);
    await mkdir(destination, { mode: 0o700 });
    if (process.platform === 'win32') restrictWindowsDirectory(destination);
    for (const [file, body] of Object.entries({ 'server.json': json(configs.server), 'client.json': json(configs.client), 'clients.acl': configs.acl })) {
      await writeFile(join(destination, file), body, { flag: 'wx', mode: 0o600 });
    }
    console.log('Configuraciones privadas generadas en ' + destination);
  } else if (action === 'fetch') {
    if (!['sslocal', 'ssserver', 'sing-box'].includes(v.tool) || (v.tool === 'ssserver' && process.platform !== 'linux')) {
      throw new Error('Binario no admitido para esta plataforma.');
    }
    await fetchBinary(v.tool, resolve(v.bin ?? 'bin'));
  } else if (action === 'start') {
    const exe = 'sslocal' + (process.platform === 'win32' ? '.exe' : '');
    const config = await readJson(v.config);
    if (config.locals?.length !== 1 || config.locals[0].local_address !== loopback ||
        config.locals[0].protocol !== 'socks' || config.mode !== 'tcp_and_udp') {
      throw new Error('Usa un perfil privado con SOCKS5 local 127.0.0.1 y TCP/UDP.');
    }
    checkedRun(resolve(v.bin ?? join('bin', exe)), ['-c', resolve(v.config)]);
  } else if (action === 'doctor') {
    await doctor(await readJson(v.config), v.direct, v['expect-ip']);
  } else if (action === 'scope-check') {
    await checkDirectExit(await readJson(v.config), v['expect-ip']);
  } else if (action === 'linux-config') {
    if (!v.output) throw new Error('Indica --output dentro del directorio privado.');
    await writeFile(v.output, json(makeLinuxConfig(await readJson(v.config))),
      { mode: 0o600, flag: 'wx' });
    console.log('Configuración creada en ' + v.output);
  } else {
    console.log('Comandos disponibles: init, fetch, start, doctor, scope-check y linux-config. Consulta README.md.');
    if (action && action !== 'help') process.exitCode = 1;
  }
}

if (process.argv[1] && basename(process.argv[1]) === 'relay.mjs' &&
    resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => { console.error(error.message); process.exitCode = 1; });
}
