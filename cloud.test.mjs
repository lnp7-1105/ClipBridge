import test from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { CloudLab } from './cloud.mjs'
import { MemoryKms } from './cloud-keys.mjs'
import { CloudClient, post } from './cloud-client.mjs'
import { DAY, WINDOW } from './relay.mjs'

const ordinary = { kind: 'ordinary' }
const auto = { ...ordinary, mode: 'auto' }
const pull = { mode: 'pull' }
const manual = (seq, text, kind = 'ordinary') =>
  ({ seq, op: randomUUID(), mode: 'manual', kind, text })
const skip = ({ seq, op }) => ({ seq, op, mode: 'skip' })
const A = 'LAB-普通 A 👩🏽‍💻\r\n  code.example'
const B = 'LAB-普通 B'
const C = 'LAB-普通 C'
const TEMP = 'LAB-合成临传样本'
const UNKNOWN = 'LAB-未分类样本'
const known = text => [A, B, C].includes(text)

function fixture(confirmOrdinary = known, temporaryOnly = false) {
  let time = 0
  let database = new Map()
  const now = () => time
  const kms = new MemoryKms()
  const boot = () => new CloudLab({ database, kms, now, confirmOrdinary, temporaryOnly })
  let service = boot()
  const send = request => service.request(request)
  const call = (grant, path, body = {}) => post(send, '/v1/' + path, body, grant?.token)
  const owner = call(null, 'register', { platform: 'Windows' })
  const join = platform => {
    const { invite } = call(owner, 'invite')
    return call({ token: invite }, 'join', { platform })
  }
  const client = (grant, transport = send) => {
    const board = { text: '', read() { return this.text }, write(t) { this.text = t } }
    const actions = new CloudClient(transport, grant.token, board, now)
    return { board, actions }
  }
  return {
    owner, join, call, client, send, kms,
    get database() { return database },
    get group() { return database.values().next().value },
    advance(ms) { time += ms },
    sweep() { service.sweep() },
    restart() {
      database = new Map(JSON.parse(JSON.stringify([...database])))
      service = boot()
    }
  }
}

test('Temporary mode: even an ordinary manual send never enters history, and reload loses all live rows', () => {
  const lab = fixture(() => assert.fail('must not classify temporary text for history'), true)
  const { call, owner, join } = lab
  const phone = join('iPhone')
  call(owner, 'exchange', manual(1, A))
  lab.advance(299999)
  const action = manual(1, B, 'sensitive')
  const last = call(phone, 'exchange', action)
  assert.equal(last.row.text, A)
  assert.equal(last.remainingMs, 1)
  assert.deepEqual(lab.group.history, [])
  assert.deepEqual(call(phone, 'history').labels, [])
  assert.throws(() => call(owner, 'recall', { version: 1 }), /404/)
  const saved = JSON.stringify([...lab.database])
  assert.ok(!saved.includes(JSON.stringify(A)) && !saved.includes(JSON.stringify(B)))
  lab.advance(1)
  lab.sweep()
  assert.equal(call(phone, 'exchange', skip(action)).row, null)
  lab.restart()
  assert.equal(call(owner, 'exchange', { seq:2, op:randomUUID(), mode:'pull' }).row, null)
  assert.deepEqual(lab.group.history, [])
})

test('Cloud: short-lived single-use invite, owner-only administration and immediate revocation', () => {
  const { call, owner, advance } = fixture()
  const { invite, expiresInMs } = call(owner, 'invite')
  const enroll = token => call({ token }, 'join', { platform: 'Android' })
  advance(expiresInMs)
  assert.throws(() => enroll(invite), /401/)
  const replaced = call(owner, 'invite')
  const current = call(owner, 'invite')
  assert.throws(() => enroll(replaced.invite), /401/)
  const phone = enroll(current.invite)
  assert.throws(() => enroll(current.invite), /401/)
  assert.throws(() => call(phone, 'invite'), /403/)
  assert.throws(() => call(phone, 'revoke', { id: owner.id }), /403/)
  assert.throws(() => call(owner, 'revoke', { id: owner.id }), /400/)
  const roster = call(owner, 'devices')
  assert.equal(roster.devices.length, 2)
  for (const item of roster.devices) assert.deepEqual(Object.keys(item), ['id', 'platform'])
  call(owner, 'exchange', manual(1, A))
  const request = manual(1, TEMP, 'sensitive')
  assert.equal(call(phone, 'exchange', request).row.text, A)
  call(owner, 'revoke', { id: phone.id })
  for (const [path, body] of [['exchange', skip(request)], ['exchange', manual(2, B)],
    ['history', {}], ['recall', { version: 1 }], ['devices', {}]]) {
    assert.throws(() => call(phone, path, body), /401/)
  }
  const next = enroll(call(owner, 'invite').invite)
  assert.equal(call(next, 'exchange', manual(1, C)).row, null)
})

test('Cloud: short preview maps to exact version, recall is local and Windows can leave', () => {
  const lab = fixture(t => t.startsWith('LAB-'))
  const { call, client, join, owner } = lab
  const phone = client(join('iPhone'))
  const tablet = client(join('iPad'))
  const android = client(join('Android'))
  const mac = client(join('Mac'))
  const text = 'LAB-a.b' + '字'.repeat(40) + '\r\n  👩🏽‍💻'
  for (let i = 1; i <= 22; i++) call(owner, 'exchange', manual(i, text + i))
  lab.advance(DAY)
  lab.restart()
  const list = phone.actions.history()
  assert.equal(list.labels.length, 20)
  assert.equal(new Set(list.labels).size, 20)
  assert.ok(!JSON.stringify(list).includes('👩🏽‍💻'))
  assert.ok(list.labels.every(item => !item.includes('.')))
  phone.actions.recall(list.versions[list.labels[1]])
  assert.equal(phone.board.text, text + 21)
  phone.actions.exchange(ordinary)
  android.actions.exchange(pull)
  assert.equal(android.board.text, '')
  assert.deepEqual(tablet.actions.history(), list)
  android.board.text = A
  android.actions.exchange(ordinary)
  phone.board.text = B
  phone.actions.exchange(ordinary)
  assert.equal(phone.board.text, A)
  phone.actions.exchange(ordinary)
  for (const device of [tablet, mac, android]) {
    device.actions.exchange(pull)
    assert.equal(device.board.text, B)
  }
  lab.advance(29 * DAY)
  assert.throws(() => phone.actions.recall(21), /404/)
  assert.equal(phone.board.text, A)
  assert.equal(phone.actions.history().labels.length, 2)
})

test('Cloud: explicit recall of current head cannot bounce or suppress a later new value', () => {
  const { owner, join, client, call } = fixture()
  const phone = client(join('iPhone'))
  const other = client(join('Android'))
  call(owner, 'exchange', manual(1, A))
  phone.actions.recall(1)
  phone.board.text = B
  phone.actions.exchange(ordinary)
  assert.equal(phone.board.text, B)
  other.actions.exchange(pull)
  assert.equal(other.board.text, B)
  call(owner, 'exchange', manual(2, C))
  phone.actions.recall(1)
  phone.actions.exchange(ordinary)
  assert.equal(phone.board.text, C)
  assert.deepEqual(Object.values(other.actions.history().versions), [3, 2, 1])
})

test('Cloud: manual sensitive A → ordinary B → unknown C. Durable allowlist excludes both temporary rows', () => {
  const lab = fixture()
  const { call, owner, join } = lab
  const phone = join('iPhone')
  const other = join('Mac')
  const first = manual(1, TEMP, 'sensitive')
  call(owner, 'exchange', first)
  assert.equal(call(phone, 'exchange', manual(1, B)).row.text, TEMP)
  assert.equal(call(other, 'exchange', manual(1, UNKNOWN, 'unknown')).row.text, B)
  assert.equal(call(owner, 'exchange', { mode: 'pull', seq: 2, op: randomUUID() }).row.text, UNKNOWN)
  const { group } = lab
  assert.deepEqual(Object.keys(group).sort(), ['devices', 'history', 'id', 'owner', 'version', 'wrapped'])
  assert.deepEqual(group.history.map(row => row.version), [2])
  assert.deepEqual(Object.keys(group.history[0]).sort(), ['at', 'box', 'platform', 'source', 'tag', 'version'])
  for (const device of group.devices) {
    assert.deepEqual(Object.keys(device).sort(), ['cursor', 'digest', 'id', 'op', 'platform', 'published', 'seq'])
  }
  const backup = JSON.stringify([...lab.database])
  for (const raw of [TEMP, UNKNOWN, B, first.op, owner.token, other.token, phone.token]) {
    assert.ok(!backup.includes(raw) && !backup.includes(Buffer.from(raw).toString('base64')))
  }
  lab.restart()
  assert.equal(call(other, 'recall', { version: 2 }).text, B)
  assert.throws(() => call(other, 'recall', { version: 1 }), /404/)
  assert.equal(call(phone, 'exchange', { mode: 'pull', seq: 2, op: randomUUID() }).row, null)
})

test('Cloud: default denies retention and auto, even a false ordinary declaration cannot override policy', () => {
  const cloud = new CloudLab()
  const send = input => cloud.request(input)
  const { token } = post(send, '/v1/register', { platform: 'Windows' })
  const body = manual(1, TEMP)
  assert.throws(() => post(send, '/v1/exchange', { ...body, mode: 'auto' }, token), /422/)
  assert.ok(post(send, '/v1/exchange', body, token).published)
  assert.deepEqual(post(send, '/v1/history', {}, token).labels, [])
  const { call, owner, join, client } = fixture()
  const phone = join('iPhone')
  assert.throws(() => call(phone, 'exchange', { ...manual(1, A), mode: 'auto' }), /422/)
  call(owner, 'exchange', manual(1, A, 'sensitive'))
  assert.equal(call(phone, 'exchange', manual(1, UNKNOWN)).row.text, A)
  assert.deepEqual(call(owner, 'history').labels, [])
  const desktop = client(join('Mac'), () => assert.fail('unclassified auto must not be sent'))
  desktop.board.text = TEMP
  desktop.actions.exchange({ mode: 'auto' })
  desktop.actions.exchange({ mode: 'auto', kind: 'sensitive' })
})

test('Cloud: 0/29/30/59 second boundaries, skip retry never renews the original reply or head', () => {
  const { call, join, owner, advance } = fixture()
  const phone = join('iPhone')
  const other = join('Android')
  const mac = join('Mac')
  call(owner, 'exchange', manual(1, TEMP, 'sensitive'))
  advance(WINDOW - 1000)
  const request = manual(1, B)
  const reply = call(phone, 'exchange', request)
  assert.equal(reply.row.text, TEMP)
  assert.equal(reply.remainingMs, 1000)
  advance(1000)
  const retry = call(phone, 'exchange', skip(request))
  assert.ok(retry.published && !retry.row && retry.remainingMs === 0)
  advance(WINDOW - 1001)
  assert.equal(call(other, 'exchange', { seq: 1, op: randomUUID(), mode: 'pull' }).remainingMs, 1)
  advance(1)
  assert.equal(call(mac, 'exchange', { seq: 1, op: randomUUID(), mode: 'pull' }).row, null)
  assert.equal(call(mac, 'recall', { version: 2 }).text, B)
})

for (const loss of ['before', 'after', 'restart']) {
  test('Cloud: no-body recovery after loss ' + loss + ' preserves later C', () => {
    const lab = fixture()
    const { call, join, owner, send, client } = lab
    let attempt = 0
    const phone = client(join('iPhone'), request => {
      attempt++
      if (attempt === 1) {
        if (loss !== 'before') assert.equal(send(request).status, 200)
        throw Error('connection lost')
      }
      if (attempt === 2) {
        const body = JSON.parse(request.body)
        assert.deepEqual(Object.keys(body).sort(), ['mode', 'op', 'seq'])
        assert.equal(body.mode, 'skip')
      }
      return send(request)
    })
    call(owner, 'exchange', manual(1, A))
    phone.board.text = B
    assert.throws(() => phone.actions.exchange(ordinary), /connection lost/)
    assert.throws(() => phone.actions.recall(1), /pending/)
    if (loss === 'restart') lab.restart()
    call(owner, 'exchange', manual(2, C))
    phone.actions.exchange(ordinary)
    assert.equal(phone.board.text, loss === 'after' ? A : B)
    assert.ok(!phone.actions.hasPending)
    phone.actions.exchange(pull)
    assert.equal(phone.board.text, C)
    assert.equal(lab.group.version, loss === 'before' ? 2 : 3)
  })
}

test('Cloud: user copy and delayed response both block clipboard overwrite', () => {
  for (const change of [true, false]) {
    const { client, call, join, owner, send, advance } = fixture()
    const phone = client(join('iPhone'), request => {
      assert.throws(() => phone.actions.exchange(), /busy/)
      const response = send(request)
      if (change) phone.board.text = C
      else advance(WINDOW)
      return response
    })
    call(owner, 'exchange', manual(1, A))
    phone.board.text = B
    phone.actions.exchange(ordinary)
    assert.equal(phone.board.text, change ? C : B)
  }
})

test('Cloud: keys and dedup are per group, same-text re-encryption replaces the old version', () => {
  const lab = fixture()
  const { call, owner } = lab
  const stranger = call(null, 'register', { platform: 'Windows' })
  call(owner, 'exchange', manual(1, A))
  assert.deepEqual(call(stranger, 'history').labels, [])
  assert.throws(() => call(stranger, 'recall', { version: 1 }), /404/)
  call(stranger, 'exchange', manual(1, A))
  const [one, two] = lab.database.values()
  const old = one.history[0]
  assert.ok(one.wrapped !== two.wrapped && old.tag !== two.history[0].tag)
  assert.throws(() => lab.kms.unlock(two).decrypt(old))
  assert.throws(() => lab.kms.unlock({ ...two, wrapped: one.wrapped }))
  call(owner, 'exchange', manual(2, A))
  assert.equal(lab.group.history.length, 1)
  const latest = lab.group.history[0]
  assert.ok(old.tag === latest.tag && old.box !== latest.box)
  assert.throws(() => call(owner, 'recall', { version: 1 }), /404/)
  assert.equal(call(stranger, 'recall', { version: 1 }).text, A)
})

test('Cloud: changed history, metadata, wrapped key or KMS cannot produce plaintext', () => {
  const lab = fixture()
  const { call, owner, database } = lab
  call(owner, 'exchange', manual(1, A))
  lab.restart()
  const row = lab.group.history[0]
  const flip = b64 => {
    const bytes = Buffer.from(b64, 'base64')
    bytes[12] ^= 1
    return bytes.toString('base64')
  }
  for (const [field, changed] of Object.entries({
    version: 2, at: 1, platform: 'Mac', source: randomUUID(), tag: '0'.repeat(64), box: flip(row.box)
  })) {
    const original = row[field]
    row[field] = changed
    assert.throws(() => call(owner, 'history'), /503/)
    assert.throws(() => call(owner, 'recall', { version: row.version }), /503/)
    row[field] = original
  }
  lab.group.wrapped = flip(lab.group.wrapped)
  assert.throws(() => call(owner, 'history'), /503/)
  const wrongKms = new CloudLab({ database, now: () => 0 })
  assert.throws(() => post(req => wrongKms.request(req), '/v1/history', {}, owner.token), /503/)
})

test('Cloud: failed read, encryption or storage write leaves publication and cursor untouched', () => {
  for (const fault of ['decrypt', 'encrypt', 'commit']) {
    const lab = fixture()
    const { call, owner, join, kms, database } = lab
    const phone = join('iPhone')
    call(owner, 'exchange', manual(1, A))
    const before = JSON.stringify([...database])
    const fail = () => { throw Error(TEMP) }
    if (fault === 'commit') database.set = fail
    else {
      const unlock = kms.unlock.bind(kms)
      kms.unlock = group => ({ ...unlock(group), [fault]: fail })
    }
    const request = manual(1, B)
    const reply = lab.send({ method: 'POST', path: '/v1/exchange',
      authorization: 'Bearer ' + phone.token, body: JSON.stringify(request) })
    assert.equal(reply.status, 503)
    assert.ok(reply.body === '{"error":"unavailable"}')
    assert.ok(before === JSON.stringify([...database]))
    delete database.set
    delete kms.unlock
    assert.equal(call(phone, 'exchange', request).row.text, A)
    assert.equal(lab.group.version, 2)
  }
})

test('Cloud: body and authorization allowlists, no reflection, sequence conflict, no-store', () => {
  const { owner, send, call } = fixture()
  const base = { method: 'POST', path: '/v1/exchange', authorization: 'Bearer ' + owner.token }
  const request = manual(1, A)
  for (const invalid of [
    { ...request, source: TEMP }, { ...request, group: TEMP }, { ...request, at: 0 },
    { ...request, mode: 'skip' }, { ...request, mode: 'pull' }, { ...request, op: TEMP },
    { ...request, text: '\ud800' }, { ...request, kind: false }, { ...request, seq: '1' }
  ]) {
    const result = send({ ...base, body: JSON.stringify(invalid) })
    assert.equal(result.status, 400)
    assert.ok(result.body === '{"error":"invalid_request"}')
    assert.equal(result.headers['Cache-Control'], 'no-store')
  }
  assert.equal(send({ ...base, body: TEMP }).status, 400)
  assert.equal(send({ ...base, method: 'GET', body: '{}' }).status, 405)
  assert.equal(send({ ...base, authorization: undefined, body: '{}' }).status, 401)
  assert.throws(() => call(owner, 'exchange', manual(1, '界'.repeat(22000))), /413/)
  assert.throws(() => call(owner, 'exchange', manual(2, B)), /409/)
  const success = send({ ...base, body: JSON.stringify(request) })
  assert.equal(success.status, 200)
  assert.equal(success.headers['Cache-Control'], 'no-store')
  assert.throws(() => call(owner, 'exchange', manual(1, C)), /409/)
  assert.deepEqual(call(owner, 'exchange', request), JSON.parse(success.body))
})

test('Cloud: desktop automation publishes without consuming A as a reply; manual pull never posts clipboard text', () => {
  const { client, call, owner, join, send } = fixture()
  const phone = join('iPhone')
  const mac = client(join('Mac'))
  const windows = client(owner, request => {
    const data = JSON.parse(request.body)
    assert.ok(!Object.hasOwn(data, 'text'))
    return send(request)
  })
  call(phone, 'exchange', manual(1, A))
  mac.board.text = B
  mac.actions.exchange(auto)
  assert.equal(mac.board.text, B)
  windows.board.text = UNKNOWN
  windows.actions.exchange(pull)
  assert.equal(windows.board.text, B)
  windows.actions.exchange(ordinary)
  assert.equal(windows.board.text, B)
})

test('Cloud: durable receipts reject stale retransmission after restart without consuming later content', () => {
  const lab = fixture()
  const { call, owner, join } = lab
  const phone = join('iPhone')
  const old = manual(1, TEMP, 'sensitive')
  call(phone, 'exchange', old)
  lab.restart()
  call(owner, 'exchange', manual(1, C))
  const retried = call(phone, 'exchange', old)
  assert.ok(retried.published && retried.row === null)
  assert.equal(lab.group.version, 2)
  assert.equal(call(phone, 'exchange', { mode: 'pull', seq: 2, op: randomUUID() }).row.text, C)
  assert.throws(() => call(phone, 'exchange', old), /409/)
})

test('Cloud: desktop auto cannot consume a lost manual reply, manual recovery still works', () => {
  const { owner, call, join, client, send } = fixture()
  const phone = join('iPhone')
  call(phone, 'exchange', manual(1, TEMP, 'sensitive'))
  let requests = 0
  const desktop = client(owner, request => {
    const reply = send(request)
    if (++requests === 1) throw Error('lost')
    return reply
  })
  desktop.board.text = B
  assert.throws(() => desktop.actions.exchange(ordinary), /lost/)
  desktop.actions.exchange(auto)
  assert.equal(requests, 1)
  assert.equal(desktop.board.text, B)
  assert.ok(desktop.actions.hasPending)
  desktop.actions.exchange()
  assert.equal(desktop.board.text, TEMP)
  assert.equal(requests, 2)
})

test('Cloud: validation refusals release the sequence for the next action', () => {
  for (const [text, options, status] of [
    ['界'.repeat(22000), ordinary, 413], [UNKNOWN, auto, 422], [A, { kind: 'unsupported' }, 400]
  ]) {
    const { client, call, owner, join } = fixture()
    const phone = join('iPhone')
    const desktop = client(owner)
    desktop.board.text = text
    assert.throws(() => desktop.actions.exchange(options), error => error.status === status)
    assert.ok(!desktop.actions.hasPending)
    assert.deepEqual(desktop.actions.history().labels, [])
    desktop.board.text = A
    desktop.actions.exchange(auto)
    assert.equal(call(phone, 'exchange', { seq: 1, mode: 'pull', op: randomUUID() }).row.text, A)
  }
})
