import test from 'node:test'
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { Device, codec } from './device.mjs'
import { shortcutList } from './history.mjs'
import { DAY, Relay, WINDOW } from './relay.mjs'

const ordinary = { kind: 'ordinary' }
const auto = { ...ordinary, mode: 'auto' }
const pull = { mode: 'pull' }

function lab(days = 30) {
  let clock = 0
  const now = () => clock
  const relay = new Relay({ now, days })
  const root = randomBytes(32)
  const make = id => new Device(id, relay, root, now)
  return {
    pc: make('Windows'), phone: make('iPhone'), mac: make('Mac'), android: make('Android'),
    advance(ms) { clock += ms; relay.sweep() }
  }
}

test('Two-way swap, no echo on second press or remote desktop write', () => {
  const { pc, phone, mac, android } = lab()
  assert.equal(pc.sync('A', auto), 'A')
  assert.equal(phone.sync('B', ordinary), 'A')
  assert.equal(pc.sync('A', pull), 'B')
  assert.equal(mac.sync('', pull), 'B')
  assert.equal(android.sync('', pull), 'B')
  assert.equal(pc.begin('B', auto), null)
  assert.equal(phone.sync('A', ordinary), 'A')
  assert.deepEqual(phone.history().map(x => x.text), ['B', 'A'])
})

test('Shared history outlives the publishing desktop without reviving its live value', () => {
  let clock = 0
  const now = () => clock
  const center = new Relay({ now })
  const root = randomBytes(32)
  const join = id => new Device(id, center, root, now)
  const phone = join('iPhone')
  const android = join('Android')
  const tablet = join('iPad')
  const mac = join('Mac')
  // Windows takes no further part in history retrieval or subsequent exchanges.
  join('Windows').sync('yesterday', auto)
  clock += DAY
  assert.equal(phone.sync('', pull), '')
  const [entry] = phone.history()
  assert.equal(entry.source, 'Windows')
  assert.equal(phone.recall(entry.version), 'yesterday')
  assert.equal(phone.sync('yesterday', ordinary), 'yesterday')
  assert.equal(android.sync('', pull), '')

  android.sync('A', ordinary)
  assert.equal(phone.sync('B', ordinary), 'A')
  assert.equal(tablet.sync('', pull), 'B')
  assert.equal(android.sync('A', pull), 'B')
  assert.equal(mac.sync('', pull), 'B')
  assert.deepEqual(mac.history().map(row => row.text), ['B', 'A', 'yesterday'])
  clock = 30 * DAY
  assert.throws(() => tablet.recall(entry.version), /no longer available/)
  assert.deepEqual(tablet.history().map(row => row.text), ['B', 'A'])
})

test('iPhone rehearsal: repeat after swap, recall, then receive a fresh desktop update', () => {
  const { pc, phone, mac } = lab()
  const historyText = '最近一条，测试成功'
  pc.sync(historyText, auto)
  const saved = phone.history()[0].version
  pc.sync('CB-A', auto)
  const received = phone.sync('CB-B', ordinary)
  assert.equal(received, 'CB-A')
  assert.equal(phone.sync(received, ordinary), 'CB-A')
  const recalled = phone.recall(saved)
  assert.equal(recalled, historyText)
  assert.equal(phone.sync(recalled, ordinary), historyText)
  assert.equal(mac.sync('', pull), 'CB-B')
  pc.sync('CB-C', auto)
  assert.equal(phone.sync(recalled, ordinary), 'CB-C')
  assert.deepEqual(pc.history().map(row => row.version), [4, 3, 2, 1])
})

test('Manual exchange works for flagged or unclassified text without history', () => {
  for (const kind of ['otp', 'password', 'private-key', 'api-key', 'unknown']) {
    const { pc, phone, mac, advance } = lab()
    const sample = 'SYNTHETIC-' + kind
    assert.equal(pc.begin(sample, { kind, mode: 'auto' }), null)
    phone.sync(sample, { kind })
    assert.equal(pc.sync('', pull), sample)
    assert.deepEqual(pc.history(), [])
    advance(WINDOW)
    assert.equal(mac.sync('', pull), '')
  }
})

test('No history by default, no storage of unknown text, no resend unless explicit', () => {
  const { pc, phone, mac, advance } = lab()
  phone.sync('sample')
  advance(WINDOW)
  assert.equal(phone.sync('sample'), 'sample')
  assert.equal(pc.sync('', pull), '')
  phone.sync('sample', { resend: true })
  assert.equal(mac.sync('', pull), 'sample')
  assert.deepEqual(pc.history(), [])
})

test('30 second boundary is exclusive and reads never renew it', () => {
  const { pc, phone, mac, advance } = lab()
  pc.sync('A', auto)
  advance(WINDOW - 1)
  assert.equal(phone.sync(''), 'A')
  advance(1)
  assert.equal(mac.sync('', pull), '')
  assert.equal(mac.history()[0].text, 'A')
})

test('Simultaneous independent submissions serialize in commit order', () => {
  const { pc, phone, android, mac } = lab()
  pc.sync('A', auto)
  phone.begin('B', ordinary)
  android.begin('C', ordinary)
  const first = phone.deliver()
  const second = android.deliver()
  assert.equal(android.finish(second, 'C'), 'B')
  assert.equal(phone.finish(first, 'B'), 'A')
  assert.equal(mac.sync('', pull), 'C')
  assert.deepEqual(pc.history().map(x => x.text), ['C', 'B', 'A'])
})

test('Lost response, then retry after a different client updates the head', () => {
  const { pc, phone, mac, android } = lab()
  pc.sync('A', auto)
  phone.begin('B', ordinary)
  phone.deliver()
  mac.sync('C', auto)
  assert.equal(phone.finish(phone.deliver(), 'B'), 'A')
  assert.equal(android.sync('', pull), 'C')
  assert.deepEqual(pc.history().map(x => x.version), [3, 2, 1])
})

test('Retry cache cannot recover expired sensitive data or prolong new data', () => {
  const { pc, phone, mac, advance } = lab()
  pc.sync('sample')
  advance(3)
  phone.begin('B')
  phone.deliver()
  advance(WINDOW - 3)
  const reply = phone.deliver()
  assert.equal(reply.row, null)
  assert.equal(phone.finish(reply, 'B'), 'B')
  advance(3)
  assert.equal(mac.sync('', pull), '')
})

test('Stale pending publication is skipped and does not consume a later update', () => {
  const { pc, phone, advance } = lab()
  phone.begin('A', ordinary)
  advance(WINDOW)
  pc.sync('B', auto)
  assert.equal(phone.finish(phone.deliver(), 'A'), 'A')
  assert.deepEqual(pc.history().map(x => x.text), ['B'])
  assert.equal(phone.sync('', pull), 'B')
})

test('Late reply cannot replace newer local text or restore expired text', () => {
  const { pc, phone, mac, advance } = lab()
  pc.sync('A', auto)
  phone.begin('B')
  const response = phone.deliver()
  assert.equal(phone.finish(response, 'C'), 'C')
  advance(WINDOW - 1)
  mac.begin('', pull)
  const delayed = mac.deliver()
  advance(1)
  assert.equal(mac.finish(delayed, ''), '')
})

test('Local recall does not publish, reorder or extend retention', () => {
  const { pc, phone, mac, advance } = lab()
  pc.sync('A', auto)
  advance(100)
  pc.sync('B', auto)
  phone.sync('', pull)
  const original = phone.history()
  const selected = phone.recall(original[1].version)
  assert.equal(selected, 'A')
  assert.equal(phone.sync(selected, ordinary), 'A')
  assert.equal(mac.sync('', pull), 'B')
  assert.deepEqual(mac.history(), original)
  advance(30 * DAY - 100)
  assert.deepEqual(mac.history().map(x => x.text), ['B'])
  assert.throws(() => phone.recall(original[1].version))
})

test('Latest 20 unique items, keep full multiline text and configurable shorter TTL', () => {
  const { pc, phone, advance } = lab(1)
  for (let i = 1; i <= 24; i++) pc.sync('条目' + i, auto)
  pc.sync('条目1', auto)
  const text = '你好👋\n第二行\n' + '长文本'.repeat(1000)
  pc.sync(text, auto)
  const items = phone.history()
  assert.equal(items.length, 20)
  assert.equal(items[1].text, '条目1')
  assert.equal(phone.recall(items[0].version), text)
  assert.equal(pc.history(Infinity).length, 25)
  advance(DAY)
  assert.equal(pc.history().length, 0)
  assert.throws(() => lab(31))
})

test('Separate accounts cannot read one another through independent relay scopes', () => {
  const other = lab()
  const { pc } = lab()
  pc.sync('A', auto)
  assert.equal(other.phone.sync(''), '')
  assert.deepEqual(other.phone.history(), [])
})

test('Authenticated encryption rejects altered data, metadata, tag and wrong key', () => {
  const key = randomBytes(32)
  const writer = codec(key)
  const reader = codec(key)
  const item = writer.seal('sample', 'Windows', true)
  const again = writer.seal('sample', 'Windows', true)
  assert.notDeepEqual(again.nonce, item.nonce)
  assert.equal(again.tag, item.tag)
  assert.equal(writer.seal('sample', 'Windows', false).tag, null)
  assert.equal(reader.open(item), 'sample')
  assert.throws(() => codec(randomBytes(32)).open(item))
  for (const field of ['auth', 'data', 'nonce']) {
    const altered = structuredClone(item)
    altered[field][0] ^= 1
    assert.throws(() => reader.open(altered))
  }
  assert.throws(() => reader.open({ ...item, source: 'Other' }))
  assert.throws(() => reader.open({ ...item, tag: null }))
  assert.throws(() => reader.open({ ...item, auth: item.auth.slice(0, 4) }))
})

test('A delayed first response cannot reuse the send time of a later retry', () => {
  const { pc, phone, advance } = lab()
  pc.sync('sample')
  advance(WINDOW - 10)
  phone.begin('', pull)
  const original = phone.deliver()
  advance(11)
  assert.equal(phone.deliver().row, null)
  assert.equal(phone.finish(original, ''), '')
})

test('An expired retry never submits the acknowledged local text again', () => {
  const { pc, phone, advance } = lab()
  phone.begin('A')
  phone.deliver()
  advance(WINDOW)
  phone.finish(phone.deliver(), 'A')
  phone.sync('A')
  assert.equal(pc.sync('', pull), '')
})

test('Local recall can resolve an entry that moved off the first page', () => {
  const { pc, phone } = lab()
  pc.sync('first', auto)
  const id = phone.history()[0].version
  for (let i = 0; i < 25; i++) pc.sync('row' + i, auto)
  assert.equal(phone.recall(id), 'first')
  assert.equal(phone.history().length, 20)
})

test('History fixture round trips with distinct equal previews and all line breaks', async () => {
  const { readFileSync } = await import('node:fs')
  const { execFileSync } = await import('node:child_process')
  const { fileURLToPath } = await import('node:url')
  const sample = execFileSync(process.execPath, [fileURLToPath(new URL('sample.mjs', import.meta.url))])
  assert.equal(sample.toString(), readFileSync(new URL('history-demo.json', import.meta.url), 'utf8'))
  const { labels, values } = JSON.parse(sample)
  assert.equal(labels.length, 20)
  assert.equal(Object.keys(values).length, 20)
  assert.ok(labels.every(s => typeof values[s] === 'string'))
  assert.ok(values[labels[1]].endsWith('（甲）'))
  assert.ok(values[labels[2]].endsWith('（乙）'))
  assert.equal(values[labels[3]], '第一行\n第二行\n第三行')
  assert.equal(values[labels[5]], 'https://example.org/clipboard')
  assert.equal(values[labels[6]], 'if (item.ok) {\n  show(item.text)\n}')
  assert.equal(values[labels[19]], '最后一项也可以选择')
})

test('Shortcut keys avoid dotted paths while dotted and lookalike originals stay distinct', () => {
  const texts = ['a.b', 'a．b', 'https://example.org/a.b', '  x.y\r\n\tz  ']
  const { labels, values } = shortcutList(texts.map(text => ({ source: 'PC.1', text })))
  assert.ok(labels.every(label => !label.includes('.')))
  assert.equal(new Set(labels).size, texts.length)
  assert.deepEqual(labels.map(label => values[label]), texts)
})

test('The 28th preview character can be a complete emoji sequence', () => {
  const text = '字'.repeat(27) + '👩🏽‍💻'
  const { labels, values } = shortcutList([text, text + '!'].map(text => ({ source: 'PC', text })))
  assert.ok(labels[0].endsWith(text))
  assert.ok(labels[1].endsWith(text + '…'))
  assert.equal(values[labels[1]], text + '!')
})

test('A recent reply stays valid even if the operation began 30 seconds ago', () => {
  const { pc, phone, advance } = lab()
  phone.begin('B', ordinary)
  advance(29_000)
  pc.sync('A', auto)
  const response = phone.deliver()
  advance(1_000)
  assert.equal(phone.finish(response, 'B'), 'A')
  assert.equal(pc.sync('A', pull), 'B')
})
