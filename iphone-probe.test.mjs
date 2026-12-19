import test from 'node:test'
import assert from 'node:assert/strict'
import { webcrypto } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { Script } from 'node:vm'
import { codec } from './device.mjs'

// Execute the actual pasteable file. This is a Node harness, not WebKit.
const probe = new Script(readFileSync(new URL('iphone-probe.js', import.meta.url), 'utf8'))
const success = '往返和两项篡改检查通过'
const result = (prf, crypto = success) =>
  '剪桥网页自检\n加密：' + crypto + '\nPRF：' + prf + '（未验证凭证）'

async function run(overrides = {}) {
  const replies = []
  const forbidden = []
  const context = {
    crypto: webcrypto, TextEncoder, isSecureContext: true, setTimeout, clearTimeout,
    completion: message => replies.push(message), ...overrides
  }
  for (const name of ['navigator', 'document', 'localStorage', 'sessionStorage', 'location',
    'fetch', 'XMLHttpRequest', 'WebSocket', 'indexedDB', 'console']) {
    Object.defineProperty(context, name, {
      get() { forbidden.push(name); throw Error('unexpected access') }
    })
  }
  await probe.runInNewContext(context)
  assert.deepEqual(forbidden, [])
  assert.equal(replies.length, 1)
  return replies[0]
}

function withCrypto(changes) {
  const subtle = {}
  for (const fn of ['importKey', 'deriveKey', 'encrypt', 'sign', 'decrypt'])
    subtle[fn] = webcrypto.subtle[fn].bind(webcrypto.subtle)
  return { getRandomValues: webcrypto.getRandomValues.bind(webcrypto), subtle: { ...subtle, ...changes } }
}

test('Pasteable script produces a packet the desktop codec can authenticate', async () => {
  let desktop, packet, aad
  const crypto = withCrypto({
    importKey(format, seed, ...rest) {
      desktop = codec(Buffer.from(seed))
      return webcrypto.subtle.importKey(format, seed, ...rest)
    },
    async encrypt(params, key, plain) {
      const sealed = await webcrypto.subtle.encrypt(params, key, plain)
      const bytes = Buffer.from(new Uint8Array(sealed))
      aad = JSON.parse(Buffer.from(params.additionalData).toString())
      packet = {
        source: aad[1], tag: aad[2], nonce: params.iv,
        data: bytes.subarray(0, -16), auth: bytes.subarray(-16)
      }
      return sealed
    }
  })
  assert.equal(await run({ crypto }), result('无查询接口'))
  const text = '剪桥自检 👩🏽‍💻\r\n  item.text'
  assert.equal(aad[0], 1)
  assert.equal(packet.source, '自检')
  assert.ok(packet.tag === desktop.seal(text, '自检', true).tag)
  assert.equal(desktop.open(packet), text)
})

test('PRF is a client declaration only; absent fields and errors stay distinct', async () => {
  for (const [caps, expected] of [
    [{ 'extension:prf': true, extra: 'do not return' }, '声明支持'],
    [{ 'extension:prf': false }, '声明不支持'],
    [{}, '未声明'],
    [{ 'extension:prf': 'true' }, '未声明']
  ]) {
    const client = { getClientCapabilities: async () => caps }
    assert.equal(await run({ PublicKeyCredential: client }), result(expected))
  }
  const broken = { getClientCapabilities() { throw Error('do not return') } }
  assert.equal(await run({ PublicKeyCredential: broken }), result('检查异常'))
})

test('Insecure contexts, missing APIs and hung capability queries cannot report success', async () => {
  assert.equal(await run({ isSecureContext: false }), '剪桥自检：未确认安全上下文，未测试')
  const client = { getClientCapabilities: async () => ({ 'extension:prf': true }) }
  assert.equal(await run({ crypto: {}, PublicKeyCredential: client }), result('声明支持', '缺少 Web Crypto'))
  const stalled = { getClientCapabilities: () => new Promise(() => {}) }
  assert.equal(await run({ crypto: {}, PublicKeyCredential: stalled, setTimeout: fn => setTimeout(fn, 0) }),
    result('超时', '缺少 Web Crypto'))
})

test('A broken decryptor accepting altered data or raising an unrelated error fails the check', async () => {
  for (const [attempt, expected] of [[2, '未拒绝来源篡改'], [3, '未拒绝密文篡改'], [4, '检查异常']]) {
    let count = 0
    const crypto = withCrypto({
      async decrypt(...args) {
        count++
        if (count === attempt) return new ArrayBuffer(0)
        if (attempt === 4 && count === 2) throw Error('do not return')
        return webcrypto.subtle.decrypt(...args)
      }
    })
    assert.equal(await run({ crypto }), result('无查询接口', expected))
  }
})
