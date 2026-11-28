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
    throw new Error(label + ' must be between 1024 and 65535.');
  }
  return parsed;
}

export function publicIpv4(value) {
  if (!isIPv4(value)) throw new Error('Enter a public IPv4 address.');
  const [a, b, c] = value.split('.').map(Number);
  const reserved = a === 0 || a === 10 || a === 127 || a >= 224 ||
    (a === 100 && b >= 64 && b <= 127) || (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) || (a === 192 && (b === 168 || (b === 0 && c <= 2))) ||
    (a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100))) ||
    (a === 203 && b === 0 && c === 113);
  if (reserved) throw new Error('Enter a publicly routable IPv4 address.');
  return value;
}

function checkedRun(program, args, options = {}) {
  const result = spawnSync(program, args, { stdio: 'inherit', ...options });
  if (result.error || result.status !== 0) throw new Error(program + ' failed.');
  return result.stdout;
}

function restrictWindowsDirectory(path) {
  const identity = checkedRun('whoami.exe', ['/user', '/fo', 'csv', '/nh'], { encoding: 'utf8', stdio: 'pipe' });
  const sid = identity.match(/S-1-[\d-]+/i)?.[0];
  if (!sid) throw new Error('Windows did not return the user SID.');
  checkedRun('icacls.exe', [path, '/inheritance:r', '/grant:r', '*' + sid + ':(OI)(CI)F', '*S-1-5-18:(OI)(CI)F'],
    { stdio: 'pipe' });
}

export function makeConfigs(server, clientIp, serverPort, localPort, password) {
  publicIpv4(server);
  publicIpv4(clientIp);
  const shared = { server, server_port: port(serverPort, 'Remote port'), password, method, mode: 'tcp_and_udp', no_delay: true };
  return {
    // Bind IPv4 on the guest even when the cloud provider NATs its public IP.
    server: { ...shared, server: '0.0.0.0' },
    client: { ...shared, locals: [{ protocol: 'socks', local_address: loopback, local_port: port(localPort, 'Local port'), mode: 'tcp_and_udp' }] },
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
    throw new Error('Incomplete relay configuration.');
  }
  const server = publicIpv4(client.server);
  const relay = {
    type: 'shadowsocks', tag: 'relay', server, server_port: port(client.server_port, 'Remote port'),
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
  if (!asset) throw new Error('No pinned binary is available for this architecture.');
  const [file, sha256] = asset;
  const work = await mkdtemp(join(tmpdir(), 'phoenix-fetch-'));
  const exe = tool + (process.platform === 'win32' ? '.exe' : '');
  try {
    const response = await fetch('https://github.com/' + release.repo + '/releases/download/' + release.tag + '/' + file,
      { signal: AbortSignal.timeout(90000) });
    if (!response.ok) throw new Error('Download failed (HTTP ' + response.status + ').');
    const contents = Buffer.from(await response.arrayBuffer());
    if (createHash('sha256').update(contents).digest('hex') !== sha256) throw new Error('SHA-256 checksum mismatch.');
    const archive = join(work, file);
    await writeFile(archive, contents, { mode: 0o600 });
    const member = suite === 'sing-box' ? file.replace(/\.(?:zip|tar\.gz)$/, '') + '/' + exe : exe;
    checkedRun('tar', ['-xf', archive, '-C', work, member]);
    await mkdir(dest, { recursive: true });
    await writeFile(join(dest, exe), await readFile(join(work, member)), { flag: 'wx', mode: 0o755 });
    console.log(exe + ' verified and installed in ' + dest);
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
    const close = () => error(new Error('Incomplete SOCKS5 response.'));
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
    if (!hello.equals(Buffer.from([5, 0]))) throw new Error('The local SOCKS5 proxy rejected the handshake.');
    const target = isIPv4(address)
      ? Buffer.from([1, ...address.split('.').map(Number)])
      : Buffer.concat([Buffer.from([3, Buffer.byteLength(address)]), Buffer.from(address)]);
    const trailer = Buffer.alloc(2);
    trailer.writeUInt16BE(destinationPort);
    socket.write(Buffer.concat([Buffer.from([5, command, 0]), target, trailer]));
    const answer = await readExactly(socket, 4);
    if (answer[0] !== 5 || answer[1] !== 0) throw new Error('The SOCKS5 proxy rejected the request (' + answer[1] + ').');
    if (![1, 3, 4].includes(answer[3])) throw new Error('The SOCKS5 proxy returned an invalid address type.');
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
    tls.once('close', () => fail(new Error('The HTTPS connection closed.')));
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
      else fail(new Error('Could not determine the HTTPS egress IP (' + (status ? 'HTTP ' + status : 'incomplete HTTP response') + ').'));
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
    const timer = setTimeout(() => finish(new Error('No UDP response was received.')), 8500);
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
  const localPort = port(client.locals?.[0]?.local_port ?? 19052, 'Local port');
  const expected = publicIpv4(expectedIp ?? client.server);
  const tcp = direct ? await openTcp(ipCheck, 443) : (await requestSocks(localPort, 1, ipCheck, 443)).socket;
  try {
    if (await tlsIp(tcp) !== expected) throw new Error('The HTTPS egress IP did not match the VPS IP.');
    console.log('TCP OK · HTTPS traffic went through the VPS.');
  } finally { tcp.destroy(); }
  const proxy = direct ? null : await requestSocks(localPort, 3, '0.0.0.0', 0);
  try {
    if (proxy && !['0.0.0.0', loopback].includes(proxy.relay)) throw new Error('The proxy returned a non-local UDP listener.');
    await udpDns(proxy);
    console.log('UDP OK · The public resolver responded over the configured route.');
  } finally { proxy?.socket.destroy(); }
}

async function checkDirectExit(client, expectedIp) {
  const expected = publicIpv4(expectedIp ?? client.server);
  const socket = await openTcp(ipCheck, 443);
  try {
    if (await tlsIp(socket) === expected) {
      throw new Error('This process used the VPS IP. Check network isolation from the host.');
    }
    console.log('Isolation OK · This process used a different egress IP from the VPS.');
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
    console.log('Private configuration files created in ' + destination);
  } else if (action === 'fetch') {
    if (!['sslocal', 'ssserver', 'sing-box'].includes(v.tool) || (v.tool === 'ssserver' && process.platform !== 'linux')) {
      throw new Error('This binary is unavailable on the current platform.');
    }
    await fetchBinary(v.tool, resolve(v.bin ?? 'bin'));
  } else if (action === 'start') {
    const exe = 'sslocal' + (process.platform === 'win32' ? '.exe' : '');
    const config = await readJson(v.config);
    if (config.locals?.length !== 1 || config.locals[0].local_address !== loopback ||
        config.locals[0].protocol !== 'socks' || config.mode !== 'tcp_and_udp') {
      throw new Error('Use a private profile with a local SOCKS5 listener on 127.0.0.1 and TCP and UDP enabled.');
    }
    checkedRun(resolve(v.bin ?? join('bin', exe)), ['-c', resolve(v.config)]);
  } else if (action === 'doctor') {
    await doctor(await readJson(v.config), v.direct, v['expect-ip']);
  } else if (action === 'scope-check') {
    await checkDirectExit(await readJson(v.config), v['expect-ip']);
  } else if (action === 'linux-config') {
    if (!v.output) throw new Error('Set --output to a path inside the private directory.');
    await writeFile(v.output, json(makeLinuxConfig(await readJson(v.config))),
      { mode: 0o600, flag: 'wx' });
    console.log('Configuration created at ' + v.output);
  } else {
    console.log('Available commands: init, fetch, start, doctor, scope-check, and linux-config. See README.md.');
    if (action && action !== 'help') process.exitCode = 1;
  }
}

if (process.argv[1] && basename(process.argv[1]) === 'relay.mjs' &&
    resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => { console.error(error.message); process.exitCode = 1; });
}
