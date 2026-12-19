import test from 'node:test'
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { Device } from './device.mjs'
import { Relay, WINDOW } from './relay.mjs'

const ordinary = { kind: 'ordinary' }
const auto = { ...ordinary, mode: 'auto' }
const pull = { mode: 'pull' }

function setup() {
  let time = 0
  const now = () => time
  const relay = new Relay({ now })
  const root = randomBytes(32)
  const slot = Device.slot('phone', relay, root, now)
  return {
    open: () => slot.open(),
    pc: new Device('PC', relay, root, now),
    other: new Device('other', relay, root, now),
    advance(ms) { time += ms; relay.sweep() }
  }
}

test('Each button press gets a fresh client without returning a received or recalled value', () => {
  const { pc, open, other } = setup()
  pc.sync('H', auto)
  pc.sync('A', auto)
  const list = open().history()
  assert.equal(open().recall(list[1].version), 'H')
  assert.equal(open().sync('H', ordinary), 'A')
  assert.equal(open().sync('A', ordinary), 'A')
  assert.equal(other.sync('', pull), 'A')
  assert.deepEqual(open().history(), list)
  assert.equal(open().sync('B', ordinary), 'B')
  open().sync('B', ordinary)
  assert.deepEqual(open().history().map(row => row.version), [3, 2, 1])
})

test('Recovery never resubmits the body, consumes a later C or applies a stale completion', () => {
  const { open, pc, other } = setup()
  pc.sync('A', auto)
  const first = open()
  first.begin('B')
  const lost = first.deliver()
  other.sync('C', auto)
  assert.throws(() => open().begin('D'), /pending/)
  assert.throws(() => open().recall(1), /pending/)
  assert.equal(open().recover('B'), 'A')
  assert.equal(open().recover('D'), 'D')
  assert.throws(() => first.deliver(), /pending/)
  assert.throws(() => first.finish(lost, 'B'), /pending/)
  assert.equal(open().sync('A', ordinary), 'C')
  assert.equal(pc.sync('A', pull), 'C')
  assert.deepEqual(pc.history().map(row => row.version), [3, 1])
})

test('Interruption before delivery skips the sequence without consuming the next message', () => {
  const { open, pc, other } = setup()
  const old = open()
  old.begin('B', ordinary)
  pc.sync('A', auto)
  assert.equal(open().recover('D'), 'D')
  assert.throws(() => old.deliver(), /pending/)
  assert.equal(other.sync('', pull), 'A')
  assert.equal(open().sync('D', pull), 'A')
  assert.deepEqual(pc.history().map(row => row.text), ['A'])
})

test('A new local copy wins, and recovery cannot reset either 30 second deadline', () => {
  for (const [delay, current, expected] of [[0, 'D', 'D'], [999, 'B', 'A'], [1000, 'B', 'B']]) {
    const { open, pc, other, advance } = setup()
    pc.sync('A')
    advance(WINDOW - 1000)
    const old = open()
    old.begin('B')
    old.deliver()
    advance(delay)
    assert.equal(open().recover(current), expected)
    advance(WINDOW - delay)
    if (current === 'B') open().sync(expected, ordinary)
    assert.equal(other.sync('', pull), '')
    assert.equal(pc.history().length, 0)
  }
})

test('Repeated live packets are rejected across runs despite new metadata, fresh equal text works', () => {
  const { open, pc } = setup()
  pc.sync('A', auto)
  const first = open()
  first.begin('', pull)
  const original = first.deliver()
  assert.equal(first.finish(original, ''), 'A')
  pc.sync('B', auto)
  const second = open()
  second.begin('D', pull)
  const forged = second.deliver()
  forged.row.packet = original.row.packet
  assert.equal(second.finish(forged, 'D'), 'D')
  pc.sync('A', auto)
  assert.equal(open().sync('D', pull), 'A')
})

test('An explicit recall can repeat, but that same envelope cannot return via live sync', () => {
  const { open, pc } = setup()
  pc.sync('A', auto)
  assert.equal(open().recall(1), 'A')
  assert.equal(open().recall(1), 'A')
  assert.equal(open().sync('D', pull), 'D')
  assert.equal(open().recall(1), 'A')
})

test('A repeated explicit recall refreshes its position at the 128-packet boundary', () => {
  const { open, pc } = setup()
  for (let n = 1; n <= 129; n++) pc.sync('row ' + n, auto)
  open().recall(129)
  for (let n = 1; n <= 127; n++) open().recall(n)
  open().recall(129)
  const selected = open().recall(128)
  assert.equal(open().sync(selected, ordinary), 'row 128')
  assert.equal(pc.history()[0].version, 129)
})

test('An interrupted recovery can be claimed again but only sends skip requests', () => {
  const relay = new Relay()
  const root = randomBytes(32)
  const pc = new Device('PC', relay, root)
  const channel = relay.connect('phone')
  let queries = 0
  const slot = Device.slot('phone', { connect: () => ({
    transact(request) {
      if (request.skip) {
        assert.equal(request.packet, null)
        if (++queries === 1) throw Error('offline')
      }
      return channel.transact(request)
    }
  }) }, root)
  pc.sync('A')
  const original = slot.open()
  original.begin('B')
  original.deliver()
  const interrupted = slot.open()
  assert.ok(interrupted.hasPending)
  assert.throws(() => interrupted.recover('B'), /offline/)
  assert.throws(() => original.deliver(), /pending/)
  assert.equal(slot.open().recover('B'), 'A')
  assert.equal(queries, 2)
  assert.equal(slot.open().hasPending, false)
  assert.throws(() => interrupted.deliver(), /pending/)
  assert.equal(pc.sync('A', pull), 'B')
})

test('A relay cannot substitute a temporary packet for a history item', () => {
  const relay = new Relay()
  const root = randomBytes(32)
  const pc = new Device('PC', relay, root)
  const channel = relay.connect('phone')
  pc.sync('temporary')
  const row = channel.transact({ op: 'test', seq: 1 }).row
  const slot = Device.slot('phone', { connect: () => ({
    history: () => [row], lookup: () => row
  }) }, root)
  assert.throws(() => slot.open().history(), /invalid history/)
  assert.throws(() => slot.open().recall(row.version), /invalid history/)
})

test('A rejected forgery cannot poison the replay cache for the authentic packet', () => {
  const { pc, open } = setup()
  pc.sync('A', auto)
  const first = open()
  first.begin('', pull)
  const reply = first.deliver()
  const original = structuredClone(reply.row.packet)
  reply.row.packet.data[0] ^= 1
  assert.throws(() => first.finish(reply, ''))
  pc.sync('B', auto)
  const next = open()
  next.begin('', pull)
  const restored = next.deliver()
  restored.row.packet = original
  assert.equal(next.finish(restored, ''), 'A')
})
