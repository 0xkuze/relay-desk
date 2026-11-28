import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { test } from 'node:test';
import { makeConfigs, makeLinuxConfig, publicIpv4 } from './relay.mjs';

const key = randomBytes(32).toString('base64');

test('server accepts only the selected public client and SOCKS is local', () => {
  const setup = makeConfigs('8.8.8.8', '1.1.1.1', 18488, 19053, key);
  assert.equal(setup.server.server, '0.0.0.0');
  assert.equal(setup.server.password, setup.client.password);
  assert.equal(setup.client.server, '8.8.8.8');
  assert.equal(setup.server.mode, 'tcp_and_udp');
  assert.deepEqual(setup.client.locals[0], {
    protocol: 'socks', local_address: '127.0.0.1', local_port: 19053, mode: 'tcp_and_udp',
  });
  assert.match(setup.acl, /\[reject_all\]\n\[white_list\]\n1\.1\.1\.1\/32/);
  assert.match(setup.acl, /169\.254\.0\.0\/16/);
});

test('rejects reserved addresses, invalid ports and malformed keys', () => {
  for (const address of ['127.0.0.1', '100.64.1.2', '169.254.169.254', '192.0.2.1', '2001:db8::1', 'bad.host']) {
    assert.throws(() => publicIpv4(address));
  }
  assert.throws(() => makeConfigs('8.8.8.8', '1.1.1.1', 22, 19052, key));
  const { client } = makeConfigs('8.8.8.8', '1.1.1.1', 18388, 19052, key);
  assert.throws(() => makeLinuxConfig({ ...client, password: 'bad' }));
});

test('Linux sends namespace TCP, UDP and DNS through the relay', () => {
  const setup = makeConfigs('8.8.8.8', '1.1.1.1', 18388, 19052, key);
  const profile = makeLinuxConfig(setup.client);
  assert.equal(profile.route.final, 'relay');
  assert.equal(profile.route.default_interface, 'tap0');
  assert.equal(profile.dns.servers[0].detour, 'relay');
  assert.equal(profile.inbounds[0].route_exclude_address[0], '8.8.8.8/32');
  assert.equal(profile.outbounds.length, 1);
});

test('the namespace profile has no direct fallback and does not use automatic host-interface selection', () => {
  const setup = makeConfigs('8.8.8.8', '1.1.1.1', 18388, 19052, key);
  const profile = makeLinuxConfig(setup.client);
  assert.equal(profile.route.auto_detect_interface, undefined);
  assert.ok(profile.outbounds.every((outbound) => outbound.type === 'shadowsocks'));
  assert.equal(profile.inbounds[0].strict_route, true);
});
