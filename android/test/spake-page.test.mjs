import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { runInNewContext } from 'node:vm'
import { p256 } from '../../shortcuts/offline-probe/node_modules/@noble/curves/nist.js'
import { bytesToHex, bytesToNumberBE } from '../../shortcuts/offline-probe/node_modules/@noble/curves/utils.js'
import { sha512 } from '../../shortcuts/offline-probe/node_modules/@noble/hashes/sha2.js'
import { respond } from '../../shortcuts/offline-probe/spake.js'

const read = path => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n')
const html = read('../app/src/main/assets/cbp1.html')
const source = html.match(/<body><script>([\s\S]+)<\/script><\/body>/)[1]
const id = '11'.repeat(16)
const code = '012345'
const teamA = 'CBP1/windows/' + id
const teamB = 'CBP1/iphone'
const purpose = 'CBP1/invitation'
const bytes = value => new TextEncoder().encode(value)
const pass = pin => bytesToNumberBE(sha512(bytes('CBP1/password/' + id + '/' + pin))) % p256.Point.Fn.ORDER
const m = p256.Point.fromHex('02886e2f97ace46e55ba9dd7242579f2993b64e16ef3dcab95afd497333d8fa12f')
const share = p256.Point.BASE.multiply(7n).add(m.multiply(pass(code))).toBytes(false)
const offer = 'CBP1.' + id + '.offer.' + bytesToHex(share)

function sandbox(seedByte) {
  const random = []
  const env = {TextEncoder, TextDecoder, Uint8Array, Uint32Array, ArrayBuffer, DataView,
    crypto: { getRandomValues(b) { random.push(b.length); return b.fill(seedByte) } }}
  // No DOM, console, process, network, storage or application bridge.
  runInNewContext(source, env, {timeout: 1_000, codeGeneration: {strings: false, wasm: false}})
  return {env, random}
}

test('pinned local page has one hash-allowed script and no external resource or DOM output', () => {
  const hash = createHash('sha256').update(source).digest('base64')
  assert.ok(html.includes('default-src \'none\'; base-uri \'none\'; form-action \'none\'; ' +
    "script-src 'sha256-" + hash + "'"))
  assert.equal((html.match(/<script/g) ?? []).length, 1)
  assert.doesNotMatch(html, /\b(?:src|href|action)=|<iframe|<object|<form/i)
  assert.doesNotMatch(source, /\b(?:document|location|postMessage|fetch|eval|indexedDB|localStorage|XMLHttpRequest|WebSocket|console)\b/i)
})

test('isolated JavaScript callback matches the shared P-256 implementation with a leading-zero code', () => {
  const {env, random} = sandbox(2)
  const result = env.cbmRespond(offer, code)
  // Noble also obtains randomness for point operations. Only the key seed
  // length is part of the reference computation.
  assert.ok(random.includes(p256.lengths.seed))
  const y = bytesToNumberBE(p256.utils.randomSecretKey(new Uint8Array(p256.lengths.seed).fill(2)))
  const expected = respond(bytes(teamA), bytes(teamB), bytes(purpose), share, pass(code), y)
  assert.ok(result === 'CBP1.' + id + '.proof.' + bytesToHex(expected.sent) +
    bytesToHex(expected.confirm) + '.' + bytesToHex(expected.key) + '.' + bytesToHex(expected.expected))
  assert.equal(result.split('.').slice(0, 4).join('.').length, 238)
})

test('wrong code and independent random values change the confirmation; malformed inputs return null', () => {
  const a = sandbox(2).env
  const b = sandbox(3).env
  assert.ok(a.cbmRespond(offer, code) !== b.cbmRespond(offer, code))
  assert.ok(a.cbmRespond(offer, code) !== a.cbmRespond(offer, '112345'))
  for (const [packet, pin] of [[offer, '12345'], [offer, code + '\n'],
      [offer + '\n', code], [offer.slice(0, -128) + '0'.repeat(128), code],
      [offer.replace('.offer.', '.sealed.'), code]]) {
    assert.equal(a.cbmRespond(packet, pin), null)
  }
})

test('application blocks cleartext, backup and extra exported components', () => {
  const manifest = read('../app/src/main/AndroidManifest.xml')
  assert.match(manifest, /android:allowBackup="false"/)
  assert.match(manifest, /android:fullBackupContent="false"/)
  assert.match(manifest, /android:usesCleartextTraffic="false"/)
  assert.equal((manifest.match(/android:exported="true"/g) ?? []).length, 1)
  assert.doesNotMatch(manifest, /<provider\b|<receiver\b|<service\b|android.intent.action.VIEW/)
  const config = read('../app/src/main/res/xml/network_security_config.xml')
  assert.match(config, /cleartextTrafficPermitted="false"/)
  assert.match(config, /<certificates src="system"/)
  assert.doesNotMatch(config, /<debug-overrides|src="user"/)
  const sandboxConfig = read('../app/src/main/java/io/clipbridge/cbm1/OfflineSpake.java')
  assert.match(sandboxConfig, /setBlockNetworkLoads\(true\)/)
  assert.match(sandboxConfig, /setAllowFileAccess\(false\)/)
  assert.match(sandboxConfig, /setAllowContentAccess\(false\)/)
  assert.doesNotMatch(sandboxConfig, /addJavascriptInterface|onReceivedSslError/)
})
