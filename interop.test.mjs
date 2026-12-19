import test from 'node:test'
import assert from 'node:assert/strict'
import { constants, createPublicKey, publicEncrypt, randomBytes, webcrypto } from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { codec } from './device.mjs'
import { Relay, WINDOW } from './relay.mjs'
import { decodePacket, encodePacket } from './wire.mjs'

const A = '合成 A 👩🏽‍💻\r\n  item.text\n'
const B = '合成 B\n\thttps://example.org/交换'
const script = fileURLToPath(new URL('./interop_peer.py', import.meta.url))
const available = spawnSync('python3', ['-I', '-B', '-c', 'import cryptography'], {
  stdio: 'ignore', timeout: 5000
}).status === 0
const options = { timeout: 20000, skip: !available && 'requires python3 and cryptography' }

// Sequential test control only. No root key, private key, or plaintext is
// passed on the command line or in the messages between the two processes.
async function peer(t) {
  const child = spawn('python3', ['-I', '-B', script], { stdio: ['pipe', 'pipe', 'ignore'] })
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]()
  t.after(() => child.stdin.end())
  async function exchangeLine(line) {
    child.stdin.write(line + '\n')
    const { value, done } = await lines.next()
    if (done) throw Error('test peer stopped')
    try {
      return JSON.parse(value)
    } catch {
      throw Error('invalid test peer response')
    }
  }
  const ask = (op, args = {}) => exchangeLine(JSON.stringify({ op, ...args }))
  // Direct connection simulates an authenticated public-key scan, not a
  // public key supplied by the relay. Neither pairing step uses Relay.
  const key = createPublicKey({
    key: Buffer.from(await ask('public'), 'base64'), format: 'der', type: 'spki'
  })
  assert.equal(key.asymmetricKeyType, 'rsa')
  assert.equal(key.asymmetricKeyDetails.modulusLength, 3072)
  return {
    wrap: root => publicEncrypt({
      key, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash: 'sha256',
      oaepLabel: Buffer.from('clip-lab/pair/1')
    }, root).toString('base64'),
    pair: wrapped => ask('pair', { wrapped }),
    seal: (sample, kind) => ask('seal', { sample, kind }),
    check: (packet, sample) => ask('check', { packet, sample }),
    checkRaw: raw => exchangeLine('{"op":"check","sample":"a","packet":' + raw + '}')
  }
}

function flip(value) {
  const bytes = Buffer.from(value, 'base64')
  bytes[0] ^= 1
  return bytes.toString('base64')
}

test('Simulated PRF output unlocks a local non-exportable root for Web Crypto', async () => {
  // Start AFTER a hypothetical authenticator response. No WebAuthn or Apple device here.
  const { subtle } = webcrypto
  const root = randomBytes(32)
  const packet = codec(root).seal(A, '设备甲', false)
  const simulatedPrf = randomBytes(32)
  const localKey = output => subtle.importKey('raw', output, 'AES-GCM', false, ['encrypt', 'unwrapKey'])
  const params = {
    name: 'AES-GCM', iv: randomBytes(12), additionalData: Buffer.from('clip-lab/local/1/account-A')
  }
  const locked = await subtle.encrypt(params, await localKey(simulatedPrf), root)
  const unlock = async (output, blob = locked, context = params) =>
    subtle.unwrapKey('raw', blob, await localKey(output), context, 'HKDF', false, ['deriveKey'])
  const recovered = await unlock(simulatedPrf)
  assert.equal(recovered.extractable, false)
  const aes = await subtle.deriveKey({
    name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(), info: Buffer.from('clip-lab/encryption')
  }, recovered, { name: 'AES-GCM', length: 256 }, false, ['decrypt'])
  const text = await subtle.decrypt({
    name: 'AES-GCM', iv: packet.nonce, additionalData: Buffer.from(JSON.stringify([1, '设备甲', null]))
  }, aes, Buffer.concat([packet.data, packet.auth]))
  assert.equal(Buffer.from(text).toString(), A)
  await assert.rejects(unlock(randomBytes(32)), { name: 'OperationError' })
  await assert.rejects(unlock(simulatedPrf, locked, {
    ...params, additionalData: Buffer.from('clip-lab/local/1/account-B')
  }), { name: 'OperationError' })
  const damaged = new Uint8Array(locked.slice(0))
  damaged[0] ^= 1
  await assert.rejects(unlock(simulatedPrf, damaged), { name: 'OperationError' })
})

test('Only the intended test peer can unwrap the account key; old keys cannot read new data', options, async t => {
  const first = await peer(t)
  const second = await peer(t)
  const oldRoot = randomBytes(32)
  const wrapped = first.wrap(oldRoot)
  assert.equal(await second.pair(wrapped), 'invalid input')
  assert.equal(await first.pair(flip(wrapped)), 'invalid input')
  assert.equal(await first.pair(wrapped), true)
  assert.equal(await first.pair(wrapped), 'invalid input')
  const newRoot = randomBytes(32)
  assert.equal(await second.pair(second.wrap(newRoot)), true)
  const packet = encodePacket(codec(newRoot).seal(A, '设备甲', true))
  assert.equal(await second.check(packet, 'a'), true)
  assert.equal(await first.check(packet, 'a'), 'authentication failed')
  const other = decodePacket(await second.seal('b', 'ordinary'))
  assert.throws(() => codec(oldRoot).open(other))
})

test('Node and Python exchange ciphertext through one Relay and deduplicate ordinary history', options, async t => {
  const root = randomBytes(32)
  const node = codec(root)
  const python = await peer(t)
  assert.equal(await python.pair(python.wrap(root)), true)
  const relay = new Relay()
  const left = relay.connect('设备甲')
  const right = relay.connect('设备乙')
  const a = encodePacket(node.seal(A, '设备甲', true))
  const b = await python.seal('b', 'ordinary')
  const send = (channel, seq, packet) => {
    const request = JSON.stringify({ seq, op: 'test-' + seq, packet })
    if (packet) {
      decodePacket(packet)
      assert.deepEqual(Object.keys(packet).sort(), ['auth', 'data', 'nonce', 'source', 'tag', 'v'])
      for (const value of [JSON.stringify(A), JSON.stringify(B), root.toString('base64'), root.toString('hex')])
        assert.ok(!request.includes(value))
    }
    return JSON.parse(JSON.stringify(channel.transact(JSON.parse(request))))
  }
  assert.equal(send(left, 1, a).row, null)
  const previous = send(right, 1, b).row
  assert.equal(await python.check(previous.packet, 'a'), true)
  assert.equal(node.open(decodePacket(send(left, 2, null).row.packet)), B)
  const again = await python.seal('a', 'ordinary')
  assert.ok(again.nonce !== a.nonce && again.tag === a.tag)
  send(right, 2, again)
  const history = left.history()
  assert.deepEqual(history.map(row => row.version), [3, 2])
  assert.deepEqual(history.map(row => node.open(decodePacket(row.packet))), [A, B])
  assert.equal(await python.check(right.lookup(2).packet, 'b'), true)
})

test('Temporary and unknown packets work both ways, never enter history, and expire on time', options, async t => {
  const root = randomBytes(32)
  const node = codec(root)
  const python = await peer(t)
  assert.equal(await python.pair(python.wrap(root)), true)
  for (const kind of ['sensitive', 'unknown']) {
    let time = 0
    const relay = new Relay({ now: () => time })
    const left = relay.connect('设备甲')
    const right = relay.connect('设备乙')
    const a = encodePacket(node.seal(A, '设备甲', false))
    const b = await python.seal('b', kind)
    assert.equal(a.tag, null)
    assert.equal(b.tag, null)
    left.transact({ seq: 1, op: 'a', packet: a })
    const request = { seq: 1, op: 'b', packet: b }
    assert.equal(await python.check(right.transact(request).row.packet, 'a'), true)
    assert.equal(node.open(decodePacket(left.transact({ seq: 2, op: 'read' }).row.packet)), B)
    assert.equal(left.history().length, 0)
    time = WINDOW
    assert.equal(right.transact(request).row, null)
    assert.equal(relay.connect('late').transact({ seq: 1, op: 'late' }).row, null)
  }
})

test('Both readers reject invalid JSON fields and authenticated modifications', options, async t => {
  const root = randomBytes(32)
  const node = codec(root)
  const python = await peer(t)
  assert.equal(await python.pair(python.wrap(root)), true)
  const packet = JSON.parse(JSON.stringify(encodePacket(node.seal(A, '设备甲', true))))
  assert.equal(await python.check(packet, 'a'), true)
  // Keep the original JSON number spelling intact until both parsers see it.
  const { v, ...rest } = packet
  assert.equal(v, 1)
  for (const literal of ['1.0', '1e0', 'true', '"1"']) {
    const raw = '{"v":' + literal + ',' + JSON.stringify(rest).slice(1)
    if (literal === '1.0' || literal === '1e0') {
      assert.equal(node.open(decodePacket(JSON.parse(raw))), A)
      assert.equal(await python.checkRaw(raw), true)
    } else {
      assert.throws(() => decodePacket(JSON.parse(raw)), /invalid encrypted packet/)
      assert.equal(await python.checkRaw(raw), 'invalid input')
    }
  }
  for (const patch of [{ v: 2 }, { extra: true }, { tag: '' }, { source: '' },
    { auth: packet.auth.slice(4) }, { nonce: 'AAAA' }, { data: packet.data + '\n' }]) {
    const bad = { ...packet, ...patch }
    assert.throws(() => decodePacket(bad), /invalid encrypted packet/)
    assert.equal(await python.check(bad, 'a'), 'invalid input')
  }
  for (const patch of [{ source: '设备乙' }, { tag: null },
    ...['nonce', 'data', 'auth'].map(field => ({ [field]: flip(packet[field]) }))]) {
    const bad = { ...packet, ...patch }
    assert.throws(() => node.open(decodePacket(bad)))
    assert.equal(await python.check(bad, 'a'), 'authentication failed')
  }
})
