// Offline research only. No listener, disk keys, Apple account or system clipboard.
import test from 'node:test'
import assert from 'node:assert/strict'
import { generateKeyPairSync, randomBytes, webcrypto } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { once } from 'node:events'
import stream from 'node:stream'
import { connect, createSecureContext, TLSSocket } from 'node:tls'
import { Device, codec } from './device.mjs'
import { Relay, WINDOW } from './relay.mjs'
import { CloudLab } from './cloud.mjs'

// Two API surfaces of Node, NOT a test of Safari or Shortcuts.
test('Web Crypto and the lab codec agree on ordinary and temporary packets', async () => {
  const { subtle } = webcrypto
  const root = randomBytes(32)
  const desktop = codec(root)
  const base = await subtle.importKey('raw', root, 'HKDF', false, ['deriveKey'])
  const derive = (purpose, algorithm, usages) => subtle.deriveKey({
    name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(),
    info: Buffer.from('clip-lab/' + purpose)
  }, base, algorithm, false, usages)
  const aes = await derive('encryption', { name: 'AES-GCM', length: 256 }, ['encrypt', 'decrypt'])
  const mac = await derive('dedup', { name: 'HMAC', hash: 'SHA-256', length: 256 }, ['sign'])
  const text = '示例👩🏽‍💻\r\n  item.text'
  for (const keep of [true, false]) {
    const tag = keep
      ? Buffer.from(await subtle.sign('HMAC', mac, Buffer.from(text))).toString('hex')
      : null
    const params = (source, iv) => ({
      name: 'AES-GCM', iv, tagLength: 128,
      additionalData: Buffer.from(JSON.stringify([1, source, tag]))
    })
    const packet = desktop.seal(text, 'PC', keep)
    assert.ok(packet.tag === tag)
    const bytes = Buffer.concat([packet.data, packet.auth])
    const plain = await subtle.decrypt(params('PC', packet.nonce), aes, bytes)
    assert.equal(Buffer.from(plain).toString(), text)
    await assert.rejects(subtle.decrypt(params('other', packet.nonce), aes, bytes),
      { name: 'OperationError' })
    const nonce = webcrypto.getRandomValues(new Uint8Array(12))
    const sealed = Buffer.from(await subtle.encrypt(params('web', nonce), aes, Buffer.from(text)))
    assert.equal(desktop.open({
      source: 'web', tag, nonce, data: sealed.subarray(0, -16), auth: sealed.subarray(-16)
    }), text)
  }
})

// Issue an ephemeral test certificate. A POSIX pipe lets OpenSSL read the
// in-memory private key via /dev/stdin. Never write the key or log stderr.
function identity() {
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'prime256v1' })
  const key = privateKey.export({ type: 'pkcs8', format: 'pem' })
  const command = 'cat | openssl req -x509 -key /dev/stdin -days 1 ' +
    '-subj /CN=pc.invalid -addext subjectAltName=DNS:pc.invalid'
  const result = spawnSync('sh', ['-c', command], { input: key, timeout: 5000 })
  if (result.status !== 0) throw Error('test certificate generation failed')
  return { key, cert: result.stdout }
}

// Carry TLS records over two in-memory byte streams, with no TCP port.
function link(t, { servername = 'pc.invalid', trusted = true } = {}) {
  const { cert, key } = identity()
  const wire = []
  const [pcSocket, phoneSocket] = stream.duplexPair()
  for (const socket of [pcSocket, phoneSocket]) {
    socket.on('data', bytes => wire.push(Buffer.from(bytes)))
  }
  const pc = new TLSSocket(pcSocket, {
    isServer: true, secureContext: createSecureContext({ key, cert, minVersion: 'TLSv1.3' })
  })
  const phone = connect({
    socket: phoneSocket,
    servername, ca: trusted ? cert : [], rejectUnauthorized: true, minVersion: 'TLSv1.3'
  })
  t.after(() => {
    phone.destroy()
    pc.destroy()
  })
  async function exchange(text, swap) {
    await once(phone, 'secureConnect')
    assert.equal(phone.getProtocol(), 'TLSv1.3')
    wire.length = 0
    const request = await send(phone, pc, text)
    const reply = swap(request)
    if (pc.destroyed) throw Error('PC disconnected before reply')
    return send(pc, phone, reply)
  }
  return { exchange, wire, pc }
}

async function send(from, to, value) {
  const bytes = Buffer.from(value)
  const received = []
  let count = 0
  from.write(bytes)
  while (count < bytes.length) {
    const chunk = to.read()
    if (!chunk) {
      await once(to, 'readable')
      continue
    }
    received.push(chunk)
    count += chunk.length
  }
  return Buffer.concat(received).toString()
}

const tlsTest = {
  timeout: 5000,
  skip: (process.platform !== 'linux' || !stream.duplexPair) && 'requires Linux and stream.duplexPair'
}

test('TLS rejects an unexpected PC name or untrusted certificate before sending', tlsTest, async t => {
  const { pc, agent } = simulation()
  pc.sync(A)
  for (const [options, code] of [
    [{ servername: 'other.invalid' }, 'ERR_TLS_CERT_ALTNAME_INVALID'],
    [{ trusted: false }, 'DEPTH_ZERO_SELF_SIGNED_CERT']
  ]) {
    const pipe = link(t, options)
    await assert.rejects(pipe.exchange(B, text => agent.sync(text)), { code })
    assert.equal(pipe.pc.readableLength, 0)
  }
  assert.equal(agent.sync('', pull), A)
})

// The physical PC hosts two logical devices with separate cursors. Only the
// PC-side representative speaks the lab protocol on behalf of the phone.
function simulation() {
  let time = 0
  const now = () => time
  const relay = new Relay({ now })
  const root = randomBytes(32)
  const make = name => new Device(name, relay, root, now)
  return {
    pc: make('Windows'), agent: make('phone'), other: make('Android'),
    advance(ms) { time += ms; relay.sweep() }
  }
}

const A = 'SYNTHETIC-A-电脑发来的内容'
const B = 'SYNTHETIC-B-手机发送\n  第二行🎈'
const pull = { mode: 'pull' }

test('Cloud JSON over TLS: server sees synthetic plaintext but captured records do not', tlsTest, async t => {
  const cloud = new CloudLab()
  async function submit(path, body, credential) {
    const pipe = link(t)
    const data = JSON.stringify({
      method: 'POST', path, body: JSON.stringify(body),
      authorization: credential && 'Bearer ' + credential
    })
    const response = await pipe.exchange(data, request => {
      if (path === '/v1/exchange') assert.ok(request.includes('SYNTHETIC-'))
      return JSON.stringify(cloud.request(JSON.parse(request)))
    })
    const capture = Buffer.concat(pipe.wire)
    assert.ok(capture.length > 0 && !capture.includes('SYNTHETIC-'))
    if (credential) assert.ok(!capture.includes(credential))
    const { status, body: json } = JSON.parse(response)
    assert.equal(status, 200)
    return JSON.parse(json)
  }
  const pc = await submit('/v1/register', { platform: 'Windows' })
  const { invite } = await submit('/v1/invite', {}, pc.token)
  const phone = await submit('/v1/join', { platform: 'iPhone' }, invite)
  const exchange = text => ({ seq: 1, op: crypto.randomUUID(), mode: 'manual', text })
  await submit('/v1/exchange', exchange(A), pc.token)
  const { row } = await submit('/v1/exchange', exchange(B), phone.token)
  assert.ok(row.text === A)
})

for (const first of ['ordinary', 'sensitive']) {
  for (const second of ['ordinary', 'sensitive', 'unknown']) {
    test(`TLS to PC, single relay: ${first} A / ${second} B`, tlsTest, async t => {
      const { pc, agent, other } = simulation()
      const pipe = link(t)
      pc.sync(A, { kind: first })
      const reply = await pipe.exchange(B, incoming => agent.sync(incoming, { kind: second }))
      assert.equal(reply, A)
      const capture = Buffer.concat(pipe.wire)
      assert.ok(capture.length > 0 && !capture.includes(A) && !capture.includes(B))
      assert.equal(agent.sync(A, { kind: 'ordinary' }), A)
      assert.equal(pc.sync(A, pull), B)
      assert.equal(other.sync('', pull), B)
      const expected = [[B, second], [A, first]].filter(([, kind]) => kind === 'ordinary')
      assert.deepEqual(other.history().map(row => row.text), expected.map(([text]) => text))
    })
  }
}

test('PC representative retries after reply loss without refreshing either expiry', () => {
  const { pc, agent, other, advance } = simulation()
  pc.sync(A)
  advance(29_000)
  agent.begin(B)
  assert.ok(agent.deliver().row)
  advance(1_000)
  const retry = agent.deliver()
  assert.equal(retry.published, true)
  assert.equal(retry.row, null)
  assert.equal(agent.finish(retry, B), B)
  advance(29_000 - 1)
  assert.equal(pc.sync(A, pull), B)
  advance(1)
  assert.equal(other.sync('', pull), '')
  assert.deepEqual(other.history(), [])
})

test('Dropped phone link after commit: a surviving PC can retry without publishing B over C', tlsTest, async t => {
  const { pc, agent, other } = simulation()
  pc.sync(A, { kind: 'ordinary' })
  const pipe = link(t)
  await assert.rejects(pipe.exchange(B, text => {
    agent.begin(text)
    agent.deliver()
    pipe.pc.destroy()
  }), /PC disconnected before reply/)
  assert.equal(other.sync('', pull), B)
  other.sync('C', { kind: 'ordinary' })
  assert.equal(agent.finish(agent.deliver(), B), A)
  assert.equal(pc.sync(A, pull), 'C')
  assert.equal(agent.sync(A, pull), 'C')
  assert.deepEqual(pc.history().map(row => row.version), [3, 1])
})
