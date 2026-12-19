import test from 'node:test'
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { createInterface } from 'node:readline'
import { request } from 'node:https'
import { once } from 'node:events'
import { pilotServer, lifetime } from './pilot.mjs'
import { temporarySession } from './text-session.mjs'
import { CloudLab } from './cloud.mjs'
import { windowsAction } from './windows.mjs'
import { digest, phoneStore, pilotOrigin } from './pairing.mjs'
import { mkdtempSync, readFileSync, rmSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { runInNewContext } from 'node:vm'
import { createRequire } from 'node:module'

const token = () => randomBytes(32).toString('hex')

async function setup(t, state) {
  // Capture both PEM blocks in memory, without a shell or /dev/stdin on Windows.
  const pem = spawnSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt',
    'ec_paramgen_curve:prime256v1', '-nodes', '-keyout', '-', '-days', '1',
    '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1'],
    { encoding: 'ascii', timeout: 5000 })
  if (pem.status !== 0) throw Error('cannot generate ephemeral certificate')
  const key = pem.stdout.match(/-----BEGIN PRIVATE KEY-----[^-]+-----END PRIVATE KEY-----/)?.[0]
  const cert = pem.stdout.match(/-----BEGIN CERTIFICATE-----[^-]+-----END CERTIFICATE-----/)?.[0]
  if (!key || !cert) throw Error('invalid ephemeral certificate output')
  let time = 0
  const windows = state?.windows ?? token(), phone = token()
  const store = state?.store ?? {
    value: digest(phone), load() { return this.value }, save(hash) { this.value = hash }
  }
  const server = pilotServer({ key, cert }, digest(windows), store, () => time, pilotOrigin, state?.mode)
  server.listen(0, '127.0.0.1')
  t.after(() => { server.close(); server.closeAllConnections() })
  await once(server, 'listening')
  const origin = 'https://127.0.0.1:' + server.address().port
  const send = (url, options) => new Promise((resolve, reject) => {
    const req = request(url, { ...options, ca: cert, agent: false }, res => {
      let data = ''
      res.setEncoding('utf8')
      res.on('data', chunk => { data += chunk })
      res.on('end', () => resolve({ ok: res.statusCode === 200, status: res.statusCode,
        headers: res.headers, text: () => data, json: () => JSON.parse(data) }))
    })
    req.on('error', reject)
    req.end(options.body)
  })
  const mobile = (route, body = {}, credential = phone) => send(origin + route, {
    method: 'POST', headers: { 'Content-Type': 'application/json',
      ...(credential === null ? {} : { Authorization: 'Bearer ' + credential }) },
    body: JSON.stringify(body)
  })
  const desktop = { text: 'CB-A' }
  function board(command) {
    if (command === 'read') return desktop.text
    const [before, next] = command.split(' ')
    if (before !== desktop.text) throw Error('changed')
    desktop.text = next
  }
  const admin = action => mobile('/pilot/pair/' + action, {}, windows)
  const redeem = ({ ticket, pin }, from = pilotOrigin) => send(origin + '/pilot/pair/redeem', {
    method: 'POST', headers: { 'Content-Type': 'application/x-www-form-urlencoded', Origin: from },
    body: new URLSearchParams({ ticket, pin }).toString()
  })
  return { mobile, desktop, origin, send, admin, redeem, windows, phone, server, cert, advance(ms) { time += ms },
    pc: action => windowsAction(origin, windows, action, board, () => time, send) }
}

const options = { skip: process.platform !== 'linux' && spawnSync('openssl', ['version']).status !== 0 && 'needs openssl', timeout: 10000 }

async function textFixture(t, mode = 'text') {
  const env = await setup(t, { mode })
  const ready = async credential => {
    const res = await env.mobile('/pilot/v2/ready', {}, credential)
    assert.equal(res.status, 200)
    const { session } = res.json()
    assert.match(session, /^[a-f0-9]{32}$/)
    return session
  }
  const session = await ready(env.phone)
  async function send(device, text, scope) {
    if (scope === undefined) {
      const probe = await env.mobile('/pilot/v2/ready', {}, device)
      if (!probe.ok) return probe
      scope = probe.json().session
    }
    const path = text === undefined ? 'pull' : 'swap'
    const result = await env.mobile('/pilot/v2/' + path, { session: scope, text }, device)
    result.ack = () => env.mobile('/pilot/v2/ack', { session: scope }, device)
    return result
  }
  return { ...env, ready, sendText: send, session }
}

const diagnostics = '/pilot/v2/diagnostics'
function inspect(env, credential = env.windows, body = {}) {
  return env.send(env.origin + diagnostics, { method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-ClipBridge-Diagnostics': 'auth-v1',
      ...(credential === null ? {} : { Authorization: 'Bearer ' + credential }) },
    body: JSON.stringify(body) })
}

test('Auth journal: explicit Windows read, no sample mode, self-logging or permit changes', options, async t => {
  const legacy = await setup(t)
  assert.equal((await inspect(legacy)).status, 400)
  const env = await setup(t, { mode: 'text' })
  for (const [who, status] of [[null, 401], [token(), 401], [env.phone, 403]]) {
    const res = await inspect(env, who)
    assert.equal(res.status, status)
    assert.deepEqual(res.json(), { error: 'rejected' })
  }
  assert.equal((await env.mobile(diagnostics, {}, env.windows)).status, 403)
  for (const body of [null, 1, [], { unexpected: 'x' }])
    assert.equal((await inspect(env, env.windows, body)).status, 400)
  const first = await inspect(env)
  assert.equal(first.headers['cache-control'], 'no-store')
  assert.deepEqual(first.json(), { elapsedMs: 0, events: [] })
  const scope = (await env.mobile('/pilot/v2/ready', {}, env.windows)).json().session
  const before = await inspect(env)
  assert.equal(before.json().events.length, 1)
  assert.equal((await inspect(env)).text(), before.text())
  assert.equal((await env.mobile('/pilot/v2/pull', { session: scope }, env.windows)).status, 200)
  env.advance(lifetime)
  assert.equal((await inspect(env)).status, 401)
})

test('Auth journal: only fixed metadata for rejected requests, old clients and unverified senders', options, async t => {
  const env = await setup(t, { mode: 'text' })
  const raw = (headers, body = '{}', method = 'POST') => env.send(env.origin + '/pilot/v2/swap',
    { method, headers: { Authorization: 'Bearer ' + env.phone, 'Content-Type': 'application/json', ...headers }, body })
  const bad = token()
  await env.mobile('/pilot/v2/ready', {}, null)
  await raw({ Authorization: 'Basic private-header' })
  await env.mobile('/pilot/v2/ready', {}, bad)
  await raw({ 'Content-Type': 'text/plain' }, 'private-body')
  await raw({}, 'x'.repeat(16385))
  await raw({}, '{')
  await raw({}, '', 'GET')
  await env.mobile('/pilot/swap', { sample: 'private-sample' })
  await env.mobile('/pilot/v2/swap', { session: 'wrong', text: 'private-text' })
  await env.mobile('/pilot/v2/swap?private-query', {})
  const invite = (await env.admin('invite')).json()
  const report = await inspect(env)
  for (const marker of [env.windows, env.phone, digest(env.phone), bad, invite.ticket, invite.pin,
    '127.0.0.1', 'private-', 'Bearer', 'wrong']) assert.ok(!report.text().includes(marker))
  const expected = [
    ['ready', 'unknown', 'missing', 401], ['swap', 'unknown', 'malformed', 401],
    ['ready', 'unknown', 'unrecognized', 401], ['swap', 'iphone', 'ok', 415],
    ['swap', 'iphone', 'ok', 413], ['swap', 'iphone', 'ok', 400],
    ['swap', 'iphone', 'ok', 405], ['legacy', 'iphone', 'ok', 400], ['swap', 'iphone', 'ok', 400]
  ]
  assert.deepEqual(report.json(), { elapsedMs: 0, events: expected.map(([stage, device, auth, status], i) =>
    ({ seq: i + 1, atMs: 0, stage, device, auth, status, delivery: 'finished' })) })
})

test('Auth journal: tracks both directions and ACK without exposing text or changing replies', options, async t => {
  const env = await textFixture(t)
  const a = 'private-A', b = 'private-B'
  const sent = await env.sendText(env.windows, a)
  assert.deepEqual(sent.json(), { text: '', published: true })
  env.advance(1200)
  const incoming = await env.sendText(env.phone, b, env.session)
  assert.deepEqual(incoming.json(), { text: a, published: true })
  const pulled = await env.sendText(env.windows)
  assert.deepEqual(pulled.json(), { text: b, published: false })
  const report = await inspect(env)
  for (const marker of [env.session, a, b, digest(a), digest(b)]) assert.ok(!report.text().includes(marker))
  assert.deepEqual(report.json().events.filter(e => e.stage !== 'ready'), [
    { seq: 3, atMs: 0, stage: 'swap', device: 'windows', auth: 'ok', status: 200,
      delivery: 'finished', published: true, returned: false },
    { seq: 4, atMs: 1200, stage: 'swap', device: 'iphone', auth: 'ok', status: 200,
      delivery: 'finished', published: true, returned: true },
    { seq: 6, atMs: 1200, stage: 'pull', device: 'windows', auth: 'ok', status: 200,
      delivery: 'finished', published: false, returned: true }
  ])
  assert.equal((await pulled.ack()).status, 200)
  assert.equal((await inspect(env)).json().events.at(-1).stage, 'ack')
})

test('Auth journal: bounded per sender class, rate limits and five-minute expiry', options, async t => {
  const env = await textFixture(t)
  env.advance(10)
  await env.ready(env.windows)
  for (let i = 0; i < 121; i++) await env.mobile('/pilot/v2/ready', {}, null)
  const report = (await inspect(env)).json()
  assert.equal(report.events.length, 34)
  assert.deepEqual(report.events.slice(0, 2).map(e => e.device), ['iphone', 'windows'])
  assert.equal(report.events.at(-1).status, 429)
  env.advance(299989)
  assert.equal((await inspect(env)).json().events.length, 34)
  env.advance(1)
  assert.equal((await inspect(env)).json().events.length, 33)
  env.advance(10)
  assert.deepEqual((await inspect(env)).json(), { elapsedMs: 300010, events: [] })
})

test('Auth journal: distinguish an interrupted request and isolate an in-flight read across re-pairing', options, async t => {
  const env = await setup(t, { mode: 'text' })
  async function begin(path, who) {
    const received = once(env.server, 'request')
    const req = request(env.origin + path, { ca: env.cert, agent: false, method: 'POST',
      headers: { Authorization: 'Bearer ' + who, 'Content-Type': 'application/json',
        'X-ClipBridge-Diagnostics': 'auth-v1' } })
    t.after(() => req.destroy())
    req.write('{')
    const [, res] = await received
    return { req, res }
  }
  const started = await begin('/pilot/v2/swap', env.phone)
  assert.equal((await inspect(env)).json().events[0].delivery, 'pending')
  const closed = once(started.res, 'close')
  started.req.on('error', () => {})
  started.req.destroy()
  await closed
  const [event] = (await inspect(env)).json().events
  assert.equal(event.delivery, 'closed')
  assert.equal(event.status, 0)
  assert.ok(!('returned' in event))
  const reading = await begin(diagnostics, env.windows)
  const grant = (await env.redeem((await env.admin('invite')).json())).text()
  await env.mobile('/pilot/v2/ready', {}, grant)
  const response = once(reading.req, 'response')
  reading.req.end('}')
  const [res] = await response
  res.resume()
  assert.equal(res.statusCode, 403)
  const fresh = (await inspect(env)).json().events
  assert.equal(fresh.length, 1)
  assert.equal(fresh[0].seq, 1)
  assert.equal(fresh[0].stage, 'ready')
})

test('Auth journal: exhausting read quota cannot block normal exchanges or revocation', options, async t => {
  const env = await textFixture(t)
  const permit = await env.ready(env.windows)
  for (let i = 0; i < 30; i++) assert.equal((await inspect(env)).status, 200)
  assert.equal((await inspect(env)).status, 429)
  assert.equal((await env.sendText(env.windows, 'first', permit)).status, 200)
  const reply = await env.sendText(env.phone, 'second', env.session)
  assert.equal(reply.json().text, 'first')
  const pull = await env.sendText(env.windows)
  assert.equal(pull.json().text, 'second')
  assert.equal((await pull.ack()).status, 200)
  assert.equal((await env.admin('invite')).status, 200)
  assert.equal((await env.admin('revoke')).status, 200)
  env.advance(60000)
  assert.equal((await inspect(env)).status, 200)
})

test('Auth journal: an old Windows ready cannot displace a post-rebind permit', options, async t => {
  const env = await textFixture(t)
  const received = once(env.server, 'request')
  const req = request(env.origin + '/pilot/v2/ready', {
    ca: env.cert, agent: false, method: 'POST',
    headers: { Authorization: 'Bearer ' + env.windows, 'Content-Type': 'application/json' }
  })
  t.after(() => req.destroy())
  const response = once(req, 'response')
  req.write('{')
  await received
  assert.equal((await env.redeem((await env.admin('invite')).json())).status, 200)
  const fresh = await env.ready(env.windows)
  req.end('}')
  const [res] = await response
  res.resume()
  assert.equal(res.statusCode, 400)
  assert.equal((await env.sendText(env.windows, 'fresh', fresh)).status, 200)
  assert.deepEqual((await inspect(env)).json().events.map(e => e.stage), ['ready', 'swap'])
})

test('Auth journal: failed replacement and failed revocation clear previous device state', options, async t => {
  for (const action of ['rebind', 'revoke']) {
    const store = { load: () => digest(token()), save() { throw Error('unavailable') } }
    const env = await setup(t, { mode: 'text', store })
    await env.mobile('/pilot/v2/ready', {}, env.windows)
    const result = action === 'rebind' ? await env.redeem((await env.admin('invite')).json()) : await env.admin('revoke')
    assert.equal(result.status, 400)
    assert.deepEqual((await inspect(env)).json().events, [])
  }
})

test('Resident text: survives 20 minutes and long uptime while messages and diagnostics expire', options, async t => {
  const env = await textFixture(t, 'resident')
  env.advance(lifetime - 1)
  assert.equal((await env.sendText(env.windows, 'one')).json().published, true)
  env.advance(299999)
  assert.equal((await env.sendText(env.phone)).json().text, 'one')
  env.advance(1)
  assert.equal((await env.sendText(env.phone)).json().text, '')
  env.advance(365 * 86400000)
  const report = (await inspect(env)).json()
  assert.ok(report.elapsedMs > 2 ** 31)
  assert.deepEqual(report.events, [])
  assert.equal((await env.sendText(env.windows, 'one')).json().published, false)
  assert.equal((await env.sendText(env.phone, 'two')).json().text, '')
  const pull = await env.sendText(env.windows)
  assert.equal(pull.json().text, 'two')
  assert.ok((await pull.ack()).ok)
  assert.equal((await inspect(env, env.phone)).status, 403)
  assert.equal((await env.mobile('/pilot/history')).status, 400)
  assert.equal((await env.mobile('/pilot/v2/ready', {}, null)).status, 401)
  assert.ok((await inspect(env)).json().events.every(e => e.atMs > 2 ** 31))
})

test('Resident text: pairing stays available, invites expire and replacement invalidates old state', options, async t => {
  const env = await textFixture(t, 'resident')
  env.advance(lifetime * 8)
  const invite = (await env.admin('invite')).json()
  assert.equal(invite.remainingMs, 90000)
  env.advance(90000)
  assert.equal((await env.redeem(invite)).status, 403)
  await env.sendText(env.windows, 'private')
  const fresh = await env.redeem((await env.admin('invite')).json())
  assert.ok(fresh.ok)
  assert.deepEqual((await inspect(env)).json().events, [])
  assert.equal((await env.sendText(env.phone)).status, 401)
  assert.equal((await env.sendText(fresh.text())).json().text, '')
  assert.ok((await env.admin('revoke')).ok)
  assert.equal((await env.sendText(fresh.text())).status, 401)
})

test('Resident text: permits and ACKs expire without extending the original reply', options, async t => {
  const env = await textFixture(t, 'resident')
  const stale = await env.ready(env.windows)
  env.advance(300000)
  assert.equal((await env.sendText(env.windows, 'late', stale)).status, 400)
  assert.equal((await env.sendText(env.phone, 'second', env.session)).status, 400)
  const current = await env.ready(env.windows)
  assert.equal((await env.sendText(env.phone, 'cross', current)).status, 400)
  assert.equal((await env.sendText(env.windows, 'one', current)).status, 200)
  assert.equal((await env.sendText(env.windows, 'duplicate', current)).status, 400)
  env.advance(299000)
  const pending = await env.sendText(env.phone)
  assert.equal(pending.json().text, 'one')
  env.advance(999)
  const retry = await env.sendText(env.phone)
  assert.equal(retry.json().text, 'one')
  env.advance(1)
  assert.equal((await retry.ack()).status, 400)
  assert.equal((await env.sendText(env.phone, 'one')).json().published, false)
})

test('Resident text: unmatched pulls have bounded markers and recover without echo', () => {
  let at = 0
  const session = temporarySession(() => at, { resident: true })
  function send(role, text) {
    const permit = session.handle(role, '/pilot/v2/ready', {})
    return text === undefined ? session.handle(role, '/pilot/v2/pull', permit)
      : session.handle(role, '/pilot/v2/swap', { ...permit, text })
  }
  for (let i = 0; i < 64; i++) {
    assert.ok(send('iphone', 'sample-' + i).published)
    assert.equal(send('windows').text, 'sample-' + i)
    assert.equal(send('windows').text, 'sample-' + i)
    at += 300000
    session.sweep()
  }
  assert.ok(send('iphone', 'next').published)
  assert.equal(send('windows'), undefined)
  assert.deepEqual(send('windows', 'sample-0'), { text: 'next', published: false })
  assert.equal(send('windows').text, 'next')
})

test('Resident text: a slow admin call cannot change the replacement pairing', options, async t => {
  for (const action of ['invite', 'revoke']) {
    const env = await textFixture(t, 'resident')
    const received = once(env.server, 'request')
    const req = request(env.origin + '/pilot/pair/' + action, {
      ca: env.cert, agent: false, method: 'POST',
      headers: { Authorization: 'Bearer ' + env.windows, 'Content-Type': 'application/json' }
    })
    t.after(() => req.destroy())
    const response = once(req, 'response')
    req.write('{')
    await received
    const replacement = await env.redeem((await env.admin('invite')).json())
    assert.ok(replacement.ok)
    req.end('}')
    const [res] = await response
    res.resume()
    assert.equal(res.statusCode, 400)
    assert.ok((await env.sendText(replacement.text())).ok)
  }
})

test('Text pilot: no version downgrade, history, recall or cross-session upload', options, async t => {
  const legacy = await setup(t)
  const env = await textFixture(t)
  for (const path of ['ready','swap','pull','ack']) {
    const other = await legacy.mobile('/pilot/v2/' + path, {})
    assert.equal(other.status, 400)
    for (const credential of [null, token()]) {
      assert.equal((await env.mobile('/pilot/v2/' + path, {}, credential)).status, 401)
    }
  }
  assert.equal((await env.sendText(env.windows, 'CB-A')).status, 200)
  for (const device of [env.windows, env.phone]) {
    for (const [path, body] of [['history', {}], ['recall',{version:1}], ['swap',{sample:'CB-A'}],
      ['pull',{}], ['v2/history',{}], ['v2/recall',{version:1}]]) {
      const res = await env.mobile('/pilot/'+path, body, device)
      assert.equal(res.status, 400)
      assert.deepEqual(res.json(), { error:'rejected' })
    }
  }
  const second = await textFixture(t)
  assert.equal((await second.sendText(second.windows,'unrelated',env.session)).status,400)
  assert.equal((await second.sendText(second.phone)).json().text,'')
  env.advance(lifetime)
  assert.equal((await env.sendText(env.phone)).status,401)
})

test('Text pilot: preserve Unicode, quotes, spacing, escaped JSON and the 1000-code-point limit', options, async t => {
  const env = await textFixture(t)
  const a = '  电脑 "A"\\ \r\nhttps://example.invalid/一 👩🏽‍💻 e\u0301\t '
  const b = '🌉'.repeat(1000)
  const first = await env.sendText(env.windows, a)
  assert.equal(first.status,200)
  assert.equal(first.json().published,true)
  assert.equal(first.json().text,'')
  const raw = (body, headers = {}) => env.send(env.origin+'/pilot/v2/swap', {
    method:'POST', headers:{ Authorization:'Bearer '+env.phone, 'Content-Type':'application/json', ...headers }, body
  })
  const escaped = '{"session":"'+env.session+'","text":"'+'\\ud83c\\udf09'.repeat(1000)+'"}'
  const res = await raw(escaped)
  assert.equal(res.status,200)
  assert.equal(res.headers['cache-control'],'no-store')
  assert.equal(res.json().text,a)
  const pulled = await env.sendText(env.windows)
  assert.equal(pulled.json().text,b)
  assert.ok((await pulled.ack()).ok)
  for (const invalid of ['', 'x\u0000y', 'a'.repeat(1001), b+'a', '\ud800', '\udfff', 0, {}, [], null]) {
    const rejected = await env.sendText(env.phone, invalid)
    assert.equal(rejected.status,400)
    assert.deepEqual(rejected.json(),{error:'rejected'})
  }
  const malformed = Buffer.concat([Buffer.from('{"session":"'+env.session+'","text":"'),Buffer.of(0xff), Buffer.from('"}')])
  assert.equal((await raw(malformed)).status,400)
  assert.equal((await raw('x'.repeat(16385))).status,413)
  assert.equal((await raw('x'.repeat(16385),{'Transfer-Encoding':'chunked'})).status,413)
  assert.equal((await env.mobile('/pilot/v2/swap',{session:env.session,text:'test',extra:true})).status,400)
  assert.equal((await env.sendText(env.windows)).json().text,'')
})

test('Text pilot: 5 minutes from first publication, no renewal from unchanged input', options, async t => {
  for (const ms of [0, 30000, 299999, 300000, 300001]) {
    const env = await textFixture(t)
    await env.sendText(env.windows, 'one')
    env.advance(ms)
    assert.equal((await env.sendText(env.windows, 'one')).json().published,false)
    const res = (await env.sendText(env.phone, 'two')).json()
    assert.equal(res.text,ms<300000?'one':'')
    assert.equal(res.published,true)
    assert.equal((await env.sendText(env.windows)).json().text,'two')
  }
})

test('Text pilot: recover unconsumed swap without republishing or bouncing an applied reply', options, async t => {
  for (const sender of ['windows','phone']) {
    const env = await textFixture(t)
    const a = env[sender], b = sender === 'windows' ? env.phone : env.windows
    await env.sendText(a,'first')
    env.advance(5000)
    const lost = (await env.sendText(b,'second')).json()
    assert.equal(lost.text,'first')
    assert.equal(lost.published,true)
    env.advance(1000)
    const retry = (await env.sendText(b,'second')).json()
    assert.equal(retry.text,'first')
    assert.equal(retry.published,false)
    const third = await env.sendText(a,'third')
    assert.equal(third.json().text,'second')
    assert.ok((await third.ack()).ok)
    const next = (await env.sendText(b,'first')).json()
    assert.equal(next.published,false)
    assert.equal(next.text,'third')
    assert.equal((await env.sendText(b,'third')).json().text,'')
    assert.equal((await env.sendText(a)).json().text,'')
  }
})

test('Text pilot: delayed retry cannot prolong either message or replace a later one', options, async t => {
  const env = await textFixture(t)
  await env.sendText(env.windows,'first')
  env.advance(100)
  await env.sendText(env.phone,'second')
  env.advance(299899)
  const last = (await env.sendText(env.phone,'second')).json()
  assert.equal(last.text,'first')
  assert.equal(last.published,false)
  env.advance(1)
  assert.equal((await env.sendText(env.phone,'second')).json().text,'')
  env.advance(100)
  assert.equal((await env.sendText(env.windows)).json().text,'')
  await env.sendText(env.windows,'third')
  const fresh = (await env.sendText(env.phone,'second')).json()
  assert.equal(fresh.text,'third')
  assert.equal(fresh.published,false)
})

test('Text pilot: retry after a third publication returns the original and leaves the third unread', options, async t => {
  for (const sender of ['windows', 'phone']) {
    const env = await textFixture(t)
    const a = env[sender], b = sender === 'windows' ? env.phone : env.windows
    await env.sendText(a, 'one')
    env.advance(100)
    assert.equal((await env.sendText(b, 'two')).json().text, 'one')
    env.advance(100)
    const third = await env.sendText(a, 'three')
    assert.equal(third.json().text, 'two')
    assert.ok((await third.ack()).ok)
    env.advance(299799)
    assert.deepEqual((await env.sendText(b, 'two')).json(), { text: 'one', published: false })
    assert.deepEqual((await env.sendText(b, 'one')).json(), { text: 'three', published: false })
    assert.deepEqual((await env.sendText(a)).json(), { text: '', published: false })
  }
})

test('Text pilot: lost pull cannot republish the expired clipboard, even when its reply expires too', options, async t => {
  for (const delay of [0, 20000]) {
    const env = await textFixture(t)
    await env.sendText(env.windows, 'old')
    env.advance(10000)
    await env.sendText(env.phone, 'fresh')
    env.advance(290000)
    const lost = await env.sendText(env.windows)
    assert.equal(lost.json().text, 'fresh')
    env.advance(delay)
    const retried = await env.sendText(env.windows, 'old')
    assert.equal(retried.json().published, false)
    assert.equal(retried.json().text, delay ? '' : 'fresh')
    assert.equal((await env.sendText(env.phone, 'fresh')).json().text, '')
  }
})

test('Text pilot: an unacknowledged pull is retryable, but only the latest matching device can acknowledge', options, async t => {
  const env = await textFixture(t)
  await env.sendText(env.phone, 'first')
  const original = await env.sendText(env.windows)
  await env.sendText(env.phone, 'second')
  const receipt = await env.ready(env.windows)
  const repeat = await env.sendText(env.windows, undefined, receipt)
  assert.equal(repeat.json().text, 'first')
  assert.equal((await original.ack()).status, 400)
  assert.equal((await env.mobile('/pilot/v2/ack', { session: receipt }, env.phone)).status, 400)
  assert.equal((await env.mobile('/pilot/v2/ack', { session: receipt, text: 'wrong' }, env.windows)).status, 400)
  assert.deepEqual((await repeat.ack()).json(), { accepted:true })
  assert.equal((await repeat.ack()).status, 400)
  const next = await env.sendText(env.windows, 'first')
  assert.deepEqual(next.json(), { text: 'second', published:false })
  assert.ok((await next.ack()).ok)
  assert.equal((await env.sendText(env.windows)).json().text, '')
})

test('Text pilot: lost write acknowledgements do not revive expired content after further empty pulls', options, async t => {
  for (const local of ['original','received','another']) {
    const env = await textFixture(t)
    await env.sendText(env.windows, 'original')
    for (const value of ['received','another']) {
      await env.sendText(env.phone, value)
      const lostAck = await env.sendText(env.windows)
      assert.equal(lostAck.json().text, value)
      // Either the write failed, or it succeeded but its acknowledgement was lost.
      env.advance(300000)
      assert.equal((await env.sendText(env.windows)).json().text, '')
      assert.equal((await env.sendText(env.windows)).json().text, '')
    }
    assert.deepEqual((await env.sendText(env.windows, local)).json(), { text:'', published:false })
    assert.equal((await env.sendText(env.phone, 'another')).json().text, '')
    assert.equal((await env.sendText(env.windows, 'user changed')).json().published, true)
    assert.equal((await env.sendText(env.windows, local)).json().published, true)
  }
})

test('Text pilot: readiness is per device, single-use and invalidates a slow preceding upload', options, async t => {
  const env = await textFixture(t)
  const old = await env.ready(env.windows)
  const first = await env.ready(env.windows)
  assert.ok(old !== first && first !== env.session)
  assert.equal((await env.sendText(env.phone, 'other', first)).status, 400)
  assert.equal((await env.sendText(env.windows, 'first', first)).status, 200)
  assert.equal((await env.sendText(env.windows, 'late', old)).status, 400)
  assert.equal((await env.sendText(env.windows, 'third')).status, 200)
  assert.equal((await env.sendText(env.windows, 'first', first)).status, 400)
  assert.equal((await env.sendText(env.phone, undefined, env.session)).json().text, 'third')
  for (const body of [{}, { text: 'wrong' }, { session: null, text: 'bad' }]) {
    assert.equal((await env.mobile('/pilot/v2/swap', body)).status,400)
  }
})

test('Text pilot: stale uploads across revocation, re-pairing and session end cannot commit', options, async t => {
  for (const change of ['revoke', 'rebind', 'expired']) {
    const env = await textFixture(t)
    const sender = change === 'revoke' ? env.phone : env.windows
    const scope = await env.ready(sender)
    const received = once(env.server, 'request')
    const req = request(env.origin + '/pilot/v2/swap', {
      ca: env.cert, agent: false, method: 'POST',
      headers: { Authorization: 'Bearer ' + sender, 'Content-Type': 'application/json' }
    })
    t.after(() => req.destroy())
    const response = once(req, 'response')
    const raw = JSON.stringify({ session: scope, text: 'late' })
    req.write(raw.slice(0,-1))
    await received
    let recipient = env.windows
    if (change === 'revoke') assert.equal((await env.admin('revoke')).status, 200)
    if (change === 'rebind') recipient = (await env.redeem((await env.admin('invite')).json())).text()
    if (change === 'expired') env.advance(lifetime)
    req.end('}')
    const [res] = await response
    res.resume()
    assert.equal(res.statusCode, change === 'rebind' ? 400 : 401)
    if (change !== 'expired') {
      assert.deepEqual((await inspect(env)).json().events, [])
      const fresh = await env.ready(recipient)
      assert.ok(fresh !== env.session)
      assert.equal((await env.sendText(recipient, undefined, fresh)).json().text, '')
    }
  }
})

test('Text pilot: idle sweep runs without requests and is released when the server closes', options, async t => {
  const sweep = t.mock.method(CloudLab.prototype, 'sweep')
  t.mock.timers.enable({ apis: ['setInterval'] })
  const env = await textFixture(t)
  await env.sendText(env.windows, 'idle')
  sweep.mock.resetCalls()
  env.advance(300000)
  t.mock.timers.tick(1000)
  assert.equal(sweep.mock.callCount(), 1)
  const closed = once(env.server, 'close')
  env.server.close()
  await closed
  t.mock.timers.tick(5000)
  assert.equal(sweep.mock.callCount(), 1)
})

test('Text pilot: rebinding and revoking invalidate the session and both live directions', options, async t => {
  const env = await textFixture(t)
  await env.sendText(env.windows, 'before pairing')
  await env.sendText(env.phone, 'old device')
  const old = await env.ready(env.windows)
  const grant = (await env.redeem((await env.admin('invite')).json())).text()
  assert.equal((await env.sendText(env.phone)).status,401)
  assert.equal((await env.sendText(env.windows,'delayed',old)).status,400)
  const paired = await env.ready(grant)
  assert.ok(paired!==env.session)
  assert.equal((await env.sendText(grant, undefined, paired)).json().text,'')
  assert.equal((await env.sendText(env.windows)).json().text,'')
  await env.sendText(grant, 'new device')
  const unrevoked = await env.ready(env.windows)
  await env.admin('revoke')
  assert.equal((await env.sendText(grant,undefined,paired)).status,401)
  assert.equal((await env.sendText(env.windows,undefined,unrevoked)).status,400)
  const fresh = await env.ready(env.windows)
  assert.equal((await env.sendText(env.windows,undefined,fresh)).json().text,'')
})

if (process.env.CLIPBRIDGE_TEXT_E2E === '1') {
  for (const mode of ['text', 'resident']) test('Text pilot: merged Windows EXE and modelled shortcut actions via loopback TLS ' + mode, { timeout: 30000 }, async t => {
    const env = await textFixture(t, mode)
    if (mode === 'resident') env.advance(365 * 86400000)
    const a = '  引号 " + \\ / \r\n👩🏽‍💻 e\u0301\t\u2028 '
    const b = '🌉'.repeat(1000)
    const encode = value => Buffer.from(value).toString('base64') + '\n'
    const run = async pc => {
      const child = process.env.CLIPBRIDGE_MONO_CONTRACT
        ? pc ? spawn(process.env.MONO, [process.env.CLIPBRIDGE_MONO_CONTRACT, join(process.cwd(), 'ClipBridge-Text.exe')])
          : spawn('python3', ['-u', 'shortcuts/test_text_workflow.py', '--contract'])
        : pc ? spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-File', 'windows-app/TextContract.ps1'], { windowsHide: true })
        : spawn('py', ['-X', 'utf8', '-u', 'shortcuts/test_text_workflow.py', '--contract'], { windowsHide: true })
      const exit = once(child, 'close')
      child.stderr.resume()
      t.after(() => { if (child.exitCode === null) child.kill() })
      child.stdin.write(encode(pc ? a : b) + encode(pc ? b : a))
      let calls = 0, ok = false, session
      for await (const line of createInterface({ input: child.stdout })) {
        if (line === 'ok') { ok = true; continue }
        const [route, encoded] = line.split(' ')
        const expected = pc ? ['ready','swap','ready','pull','ack','ready','swap'] : ['ready','swap']
        assert.ok(route === expected[calls++])
        const body = Buffer.from(encoded, 'base64')
        const msg = JSON.parse(body)
        assert.ok(Object.keys(msg).length === ({ ready: 0, swap: 2, pull: 1, ack: 1 })[route])
        if (route !== 'ready') assert.ok(msg.session && msg.session === session)
        if (route === 'swap') assert.ok(msg.text === (pc && calls === 2 ? a : b))
        const result = await env.send(env.origin+'/pilot/v2/'+route, {
          method:'POST', headers:{ Authorization:'Bearer '+(pc ? env.windows : env.phone),
            'Content-Type':'application/json; charset=utf-8' }, body
        })
        assert.equal(result.status, 200)
        if (route === 'ready') session = result.json().session
        if (pc && calls === 2) {
          assert.equal(result.json().published, true)
          env.advance(180000)
          await run(false)
          await run(false) // simulate the same original input after a lost outer reply
        }
        if (pc && calls === 5) assert.equal(result.json().accepted, true)
        if (pc && calls === 7) assert.equal(result.json().published, false)
        child.stdin.write(encode(result.text()))
      }
      assert.equal((await exit)[0], 0)
      assert.ok(ok && calls === (pc ? 7 : 2))
    }
    await run(true)
  })
}

test('Pilot HTTPS: identical C then B history can accompany different realtime replies', options, async t => {
  let baseline
  for (const delay of [5000, 29000, 30000]) {
    const { desktop, pc, advance, mobile } = await setup(t)
    desktop.text = 'CB-C'
    await pc('swap')
    advance(delay)
    const reply = (await mobile('/pilot/swap', { sample: 'CB-B' })).json()
    assert.deepEqual(reply, { sample: delay < 30000 ? 'CB-C' : '', remainingMs: 30000 - delay })
    const history = (await mobile('/pilot/history')).json()
    assert.deepEqual(history.versions, { '01 · iPhone · CB-B': 2, '02 · Windows · CB-C': 1 })
    baseline ??= history
    assert.deepEqual(history, baseline)
  }
})

test('Pilot HTTPS: Windows and Shortcuts contract exchange, no echo, local history only', options, async t => {
  const { pc, mobile, desktop } = await setup(t)
  await pc('swap')
  const phone = await mobile('/pilot/swap', { sample: 'CB-B' })
  assert.equal(phone.status, 200)
  assert.equal(phone.json().sample, 'CB-A')
  assert.equal(phone.headers['cache-control'], 'no-store')
  assert.equal((await mobile('/pilot/swap', { sample: 'CB-A' })).json().sample, '')
  await pc('pull')
  assert.equal(desktop.text, 'CB-B')
  const list = (await mobile('/pilot/history')).json()
  assert.equal(list.labels.length, 2)
  assert.match(await pc('history'), /2  01 · iPhone · CB-B/)
  const recalled = await mobile('/pilot/recall', { version: list.versions[list.labels[1]] })
  assert.equal(recalled.json().sample, 'CB-A')
  await pc('1')
  assert.equal(desktop.text, 'CB-A')
  await pc('swap')
  assert.deepEqual((await mobile('/pilot/history')).json(), list)
  desktop.text = 'CB-C'
  await pc('swap')
  assert.equal((await mobile('/pilot/pull')).json().sample, 'CB-C')
})

test('Pilot HTTPS: reject private input, extra fields, public API, unknown grants and expired sessions', options, async t => {
  const { pc, mobile, desktop, origin, advance } = await setup(t)
  desktop.text = 'not-an-approved-sample'
  await assert.rejects(pc('swap'), /not a sample/)
  await assert.rejects(fetch(origin + '/pilot/history'), /fetch failed/)
  for (const [path, body, expected] of [
    ['/pilot/swap', { sample: desktop.text }, 400], ['/pilot/swap', { sample: 'CB-C', text: 'extra' }, 400],
    ['/v1/register', { platform: 'Windows' }, 400], ['/pilot/pull', { text: 'extra' }, 400],
    ['/pilot/history?query', {}, 400], ['/pilot/swap', { sample: 'x'.repeat(300) }, 413]
  ]) {
    const result = await mobile(path, body)
    assert.equal(result.status, expected)
    assert.deepEqual(result.json(), { error: 'rejected' })
  }
  assert.equal((await mobile('/pilot/history', {}, token())).status, 401)
  assert.equal((await mobile('/pilot/history')).json().labels.length, 0)
  desktop.text = 'CB-A'
  await pc('swap')
  advance(30000)
  assert.equal((await mobile('/pilot/pull')).json().sample, '')
  advance(lifetime - 30000)
  assert.equal((await mobile('/pilot/history')).status, 401)
})

test('All pilot routes require device authorization even from the same network', options, async t => {
  const { pc, mobile } = await setup(t)
  await pc('swap')
  const list = (await mobile('/pilot/history')).json()
  const version = list.versions[list.labels[0]]
  for (const grant of [null, token()]) {
    for (const [route, body] of [
      ['swap', { sample: 'CB-C' }], ['pull', {}], ['history', {}], ['recall', { version }]
    ]) {
      const reply = await mobile('/pilot/' + route, body, grant)
      assert.equal(reply.status, 401)
      assert.equal(reply.headers['cache-control'], 'no-store')
      assert.deepEqual(reply.json(), { error: 'rejected' })
    }
  }
  assert.deepEqual((await mobile('/pilot/history')).json(), list)
  assert.equal((await mobile('/pilot/pull')).json().sample, 'CB-A')
})

test('Untrusted requests and each authorized device have independent quotas', options, async t => {
  const { mobile, pc, advance, send, origin, admin, redeem } = await setup(t)
  const invalid = token()
  for (const credential of [invalid, undefined]) {
    for (let i = 0; i < 120; i++) {
      assert.equal((await mobile('/pilot/history', {}, credential)).status, credential ? 401 : 200)
    }
    assert.equal((await mobile('/pilot/history', {}, credential)).status, 429)
    assert.equal(await pc('history'), '暂无历史')
  }
  assert.equal((await send(origin + '/pilot/pair', { method: 'GET' })).status, 200)
  const result = await redeem((await admin('invite')).json())
  assert.equal(result.status, 200)
  advance(60000)
  assert.equal((await mobile('/pilot/history', {}, result.text())).status, 200)
})

test('A newly paired phone publishes an identical sample despite the old phone baseline', options, async t => {
  const { admin, redeem, mobile, pc, desktop } = await setup(t)
  await mobile('/pilot/swap', { sample: 'CB-B' })
  await pc('pull')
  assert.equal(desktop.text, 'CB-B')
  desktop.text = 'CB-C'
  const grant = (await redeem((await admin('invite')).json())).text()
  assert.equal((await mobile('/pilot/swap', { sample: 'CB-B' }, grant)).status, 200)
  await pc('pull')
  assert.equal(desktop.text, 'CB-B')
})

test('Windows refuses the shared host on other ports before clipboard or network access', async () => {
  const calls = []
  const board = () => { calls.push('read'); return 'CB-A' }
  const send = async url => {
    calls.push(url)
    return { ok: true, json: () => ({ sample: '' }) }
  }
  for (const host of ['cb.381617.xyz', 'CB.381617.XYZ:443', 'cb.381617.xyz.:9443']) {
    await assert.rejects(windowsAction('https://' + host, token(), 'swap', board, () => 0, send),
      /invalid pilot port/)
  }
  assert.deepEqual(calls, [])
  await windowsAction('https://cb.381617.xyz:8443', token(), 'swap', board, () => 0, send)
  assert.deepEqual(calls, ['read', 'https://cb.381617.xyz:8443/pilot/swap'])
})

test('Windows sends absolute expiry through the clipboard boundary and exempts explicit recall', async () => {
  const writes = []
  const board = action => action === 'read' ? 'CB-A' : writes.push(action)
  const start = Date.now()
  const send = async () => ({ ok: true, json: () => ({ sample: 'CB-B', remainingMs: 100 }) })
  for (const action of ['pull', '1']) {
    await windowsAction('https://localhost', token(), action, board, () => 0, send)
  }
  const deadline = Number(writes[0].split(' ')[2])
  assert.ok(deadline >= start + 100 && deadline <= Date.now() + 100)
  assert.equal(writes[1], 'CB-A CB-B 0')
})

test('Camera landing page needs explicit confirmation and hides the fragment', options, async t => {
  const { send, origin, admin, redeem } = await setup(t)
  const invite = (await admin('invite')).json()
  const res = await send(origin + '/pilot/pair', { method: 'GET' })
  assert.equal(res.status, 200)
  assert.equal(res.headers['cache-control'], 'no-store')
  assert.equal(res.headers['referrer-policy'], 'same-origin')
  const html = res.text()
  const [, nonce, script] = html.match(/<script nonce="([^"]+)">([\s\S]+?)<\/script>/)
  assert.ok(res.headers['content-security-policy'].includes("script-src 'nonce-" + nonce + "'"))
  assert.ok(!html.includes(invite.ticket))
  assert.match(html, /method="post" action="\/pilot\/pair\/redeem"/)
  for (const hash of ['', '#bad', '#' + invite.ticket]) {
    let path
    const form = { hidden: true, elements: { ticket: {} }, querySelector: () => ({}) }
    runInNewContext(script, { document: { querySelector: s => s === 'form' ? form : {} },
      location: { hash }, history: { replaceState: (_, __, url) => { path = url } } }, { timeout: 500 })
    assert.equal(path, '/pilot/pair')
    assert.equal(form.hidden, hash.length !== 33)
    assert.ok(!form.elements.ticket.value)
    if (!form.hidden) {
      form.onsubmit()
      assert.ok(form.elements.ticket.value === invite.ticket)
    }
  }
  assert.equal((await redeem(invite, 'https://example.org')).status, 403)
  const results = await Promise.all([redeem(invite), redeem(invite)])
  assert.deepEqual(results.map(r => r.status).sort(), [200, 403])
  const response = results.find(r => r.ok)
  assert.equal(response.headers['content-disposition'], 'attachment; filename="iphone.access"')
  assert.equal(response.headers['content-type'], 'application/octet-stream')
  assert.equal(response.headers['cache-control'], 'no-store')
  assert.ok(/^[0-9a-f]{64}$/.test(response.text()))
})

test('Only Windows manages pairing, reissue, PIN limits and deadlines are enforced', options, async t => {
  const { admin, mobile, redeem, advance } = await setup(t)
  for (const action of ['invite', 'revoke']) {
    assert.equal((await mobile('/pilot/pair/' + action, {}, null)).status, 401)
    assert.equal((await mobile('/pilot/pair/' + action)).status, 403)
  }
  const issue = async () => (await admin('invite')).json()
  const first = await issue()
  const second = await issue()
  assert.equal((await redeem(first)).status, 403)
  const wrong = second.pin === '000000' ? '000001' : '000000'
  for (let n = 0; n < 5; n++) assert.equal((await redeem({ ...second, pin: wrong })).status, 403)
  assert.equal((await redeem(second)).status, 403)
  const expired = await issue()
  advance(90000)
  assert.equal((await redeem(expired)).status, 403)
  const revoked = await issue()
  assert.equal((await admin('revoke')).status, 200)
  assert.equal((await redeem(revoked)).status, 403)
  advance(lifetime - 92000)
  const last = await issue()
  assert.equal(last.remainingMs, 2000)
  advance(2000)
  assert.equal((await redeem(last)).status, 401)
})

test('Paired phone survives restart, replaces prior access and stays revoked across restarts', options, async t => {
  const dir = mkdtempSync(join(process.cwd(), '.pair-test-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const windows = token(), owner = digest(windows)
  const restart = () => setup(t, { store: phoneStore(dir, owner), windows })
  const a = await restart()
  const history = (env, grant) => env.mobile('/pilot/history', {}, grant)
  assert.equal((await history(a, digest(a.windows))).status, 401)
  assert.equal((await history(a, a.phone)).status, 401)
  const grant = (await a.redeem((await a.admin('invite')).json())).text()
  assert.ok(grant !== a.windows && digest(grant) === phoneStore(dir, owner).load())
  assert.equal(phoneStore(dir, digest(token())).load(), null)
  assert.deepEqual(readdirSync(dir), ['phone.sha256'])
  assert.ok(!readFileSync(join(dir, 'phone.sha256'), 'utf8').includes(grant))
  assert.equal((await a.mobile('/pilot/pair/invite', {}, grant)).status, 403)
  const unused = (await a.admin('invite')).json()
  const b = await restart()
  assert.equal((await b.redeem(unused)).status, 403)
  assert.equal((await history(b, grant)).status, 200)
  const fresh = (await b.mobile('/pilot/pair/invite', {}, a.windows)).json()
  const replacement = (await b.redeem(fresh)).text()
  assert.equal((await history(b, grant)).status, 401)
  assert.equal((await history(b, replacement)).status, 200)
  assert.equal((await b.mobile('/pilot/pair/revoke', {}, a.windows)).status, 200)
  assert.equal((await history(b, replacement)).status, 401)
  const c = await restart()
  assert.equal((await history(c, grant)).status, 401)
  assert.equal((await history(c, replacement)).status, 401)
  assert.equal((await history(c, a.windows)).status, 200)
})

test('Windows QR stays local and never embeds the PIN or owner grant', options, async t => {
  const { windows, send, origin, redeem, mobile } = await setup(t)
  let view, invite
  const transport = async (url, options) => {
    assert.equal(options.redirect, 'error')
    const res = await send(origin + new URL(url).pathname, options)
    if (url.endsWith('/invite')) invite = res.json()
    return res
  }
  const run = (action, host = pilotOrigin) => windowsAction(host, windows, action,
    () => assert.fail('clipboard touched'), Date.now, transport, v => { view = v })
  await assert.rejects(run('pair', 'https://example.com'), /invalid pairing origin/)
  await run('pair')
  assert.ok(view.pin === invite.pin && view.deadline > Date.now())
  assert.ok(view.rows.every(r => /^[01]+$/.test(r) && r.length === view.rows.length))
  assert.ok(!JSON.stringify(view).includes(windows))
  if (process.env.CLIPBRIDGE_DECODE_QR === '1') {
    const decode = createRequire(import.meta.url)('./.pilot-ops/qr-tools/jsQR.cjs')
    const n = (view.rows.length + 8) * 6
    const pixels = new Uint8ClampedArray(n * n * 4).fill(255)
    for (let i = 0; i < n * n; i++) {
      if (view.rows[Math.floor(i / n / 6) - 4]?.[Math.floor(i % n / 6) - 4] === '1')
        pixels.fill(0, i * 4, i * 4 + 3)
    }
    const decoded = decode(pixels, n, n)
    assert.ok(decoded?.data === pilotOrigin + '/pilot/pair#' + invite.ticket)
  }
  const grant = (await redeem(invite)).text()
  assert.equal((await mobile('/pilot/history', {}, grant)).status, 200)
  await run('revoke')
  assert.equal((await mobile('/pilot/history', {}, grant)).status, 401)
})

test('Failed storage never confirms pairing or retries an already consumed invitation', options, async t => {
  const { admin, redeem } = await setup(t, { store: { load: () => null, save() { throw Error() } } })
  const invite = (await admin('invite')).json()
  assert.equal((await redeem(invite)).status, 400)
  assert.equal((await redeem(invite)).status, 403)
  assert.equal((await admin('revoke')).status, 400)
})

test('Revocation while a phone upload is still arriving prevents the write', options, async t => {
  const { origin, phone, server, cert, admin, pc } = await setup(t)
  const received = once(server, 'request')
  const req = request(origin + '/pilot/swap', {
    ca: cert, agent: false, method: 'POST',
    headers: { Authorization: 'Bearer ' + phone, 'Content-Type': 'application/json' }
  })
  t.after(() => req.destroy())
  const response = once(req, 'response')
  req.write('{"sample":')
  await received
  assert.equal((await admin('revoke')).status, 200)
  req.end('"CB-C"}')
  const [res] = await response
  res.resume()
  assert.equal(res.statusCode, 401)
  assert.equal(await pc('history'), '暂无历史')
})

test('Resident v3: authenticated wake, send never consumes, retry and ACK are idempotent', options, async t => {
  const e = await textFixture(t, 'resident')
  const pc = (action, body = {}) => e.mobile('/pilot/v3/' + action, body, e.windows)
  const initial = (await pc('state')).json()
  const { epoch } = initial
  assert.equal(initial.id, 0)
  assert.equal((await e.mobile('/pilot/v3/wait', initial)).status, 403)
  assert.equal((await e.mobile('/pilot/v3/state', {}, null)).status, 401)
  const wake = pc('wait', initial)
  await e.sendText(e.phone, 'from phone')
  const update = (await wake).json()
  assert.deepEqual(update, { epoch, id: 1, conflict: false })
  const target = { epoch, id: 1 }
  const session = (await pc('ready', { epoch })).json().session
  const body = { epoch, session, text: 'windows' }
  assert.deepEqual((await pc('send', body)).json(), { published: true })
  assert.deepEqual((await pc('send', body)).json(), { published: true })
  assert.equal((await pc('send', { ...body, text: 'different' })).status, 400)
  assert.deepEqual((await pc('state')).json(), { ...target, conflict: true })
  assert.equal((await pc('auto-receive', target)).status, 400)
  assert.equal((await pc('receive', target)).json().text, 'from phone')
  const next = (await pc('ready', { epoch })).json()
  await pc('send', { ...next, epoch, text: 'newest' })
  const mobile = await e.sendText(e.phone)
  assert.equal(mobile.json().text, 'newest')
  assert.ok((await mobile.ack()).ok)
  await e.sendText(e.phone, 'new phone')
  e.advance(10000)
  assert.deepEqual((await pc('receive', target)).json(), { id: 1, remainingMs: 290000, text: 'from phone' })
  for (let i = 0; i < 2; i++) assert.ok((await pc('ack', target)).json().accepted)
  assert.equal((await pc('receive', target)).status, 400)
  const latest = (await pc('state')).json()
  assert.equal(latest.id, 4)
  e.advance(290000)
  assert.equal((await pc('state')).json().id, 0)
  assert.equal((await pc('send', body)).status, 400)
})

test('Resident v3: an explicit phone swap is automatically receivable, ACK and reset work', options, async t => {
  const e = await textFixture(t, 'resident')
  const pc = (action, body = {}) => e.mobile('/pilot/v3/' + action, body, e.windows)
  const { epoch } = (await pc('state')).json()
  const session = (await pc('ready', { epoch })).json().session
  await pc('send', { epoch, session, text: 'new local' })
  const reply = await e.sendText(e.phone, 'old mobile')
  assert.equal(reply.json().text, 'new local')
  assert.ok((await reply.ack()).ok)
  assert.equal((await e.sendText(e.phone, 'new local')).json().published, false)
  const incoming = (await pc('state')).json()
  assert.equal(incoming.conflict, false)
  assert.ok(incoming.id > 0)
  const target = { epoch, id: incoming.id }
  const received = await pc('auto-receive', target)
  assert.equal(received.status, 200)
  assert.equal(received.json().text, 'old mobile')
  assert.equal((await pc('ack', target)).json().accepted, true)
  assert.equal((await pc('state')).json().id, 0)
  const idle = (await pc('state')).json()
  const standby = pc('wait', idle)
  await new Promise(resolve => setTimeout(resolve, 50))
  await e.admin('revoke')
  const stopped = await standby
  assert.ok(stopped.status === 409 || stopped.json().epoch !== epoch)
  assert.equal((await pc('receive', target)).status, 400)
  assert.equal((await pc('ready', { epoch })).status, 400)
  assert.equal((await pc('state')).json().id, 0)
})

test('Resident v3: desktop text published after phone shortcut starts stays protected', options, async t => {
  const e = await textFixture(t, 'resident')
  const pc = (action, body = {}) => e.mobile('/pilot/v3/' + action, body, e.windows)
  const { epoch } = (await pc('state')).json()
  const phoneSession = (await e.mobile('/pilot/v2/ready', {}, e.phone)).json().session
  const desktopSession = (await pc('ready', { epoch })).json().session
  await pc('send', { epoch, session: desktopSession, text: 'newest desktop' })
  const reply = await e.mobile('/pilot/v2/swap', {
    session: phoneSession, text: 'phone text'
  }, e.phone)
  assert.equal(reply.json().text, 'newest desktop')
  const incoming = (await pc('state')).json()
  assert.equal(incoming.conflict, true)
  assert.equal((await pc('auto-receive', { epoch, id: incoming.id })).status, 400)
  assert.equal((await pc('receive', { epoch, id: incoming.id })).json().text, 'phone text')
})

test('Resident v3: a deduplicated desktop copy after phone ready still stays protected', options, async t => {
  const e = await textFixture(t, 'resident')
  const pc = (action, body = {}) => e.mobile('/pilot/v3/' + action, body, e.windows)
  const { epoch } = (await pc('state')).json()
  let session = (await pc('ready', { epoch })).json().session
  await pc('send', { epoch, session, text: 'same desktop text' })
  const delivered = await e.sendText(e.phone)
  assert.equal(delivered.json().text, 'same desktop text')
  assert.ok((await delivered.ack()).ok)

  const phoneSession = (await e.mobile('/pilot/v2/ready', {}, e.phone)).json().session
  session = (await pc('ready', { epoch })).json().session
  assert.equal((await pc('send', { epoch, session, text: 'same desktop text' })).json().published, false)
  await e.mobile('/pilot/v2/swap', { session: phoneSession, text: 'phone text' }, e.phone)
  const incoming = (await pc('state')).json()
  assert.equal(incoming.conflict, true)
  assert.equal((await pc('auto-receive', { epoch, id: incoming.id })).status, 400)
})

if (process.env.CLIPBRIDGE_RUST_E2E === '1') {
  test('Rust client over private pipes and verified loopback HTTPS: lose send and ACK', options, async t => {
    const env = await textFixture(t, 'resident')
    const child = spawn('rust-client/target/debug/examples/contract', [], { stdio: ['pipe','pipe','ignore'] })
    const exit = once(child, 'close')
    t.after(() => { if (child.exitCode === null) child.kill() })
    const routes = ['state','ready','send','send','wait','auto-receive','ack','ack','state']
    let calls = 0, done = false
    for await (const line of createInterface({ input: child.stdout })) {
      if (line === 'ok') { done = true; continue }
      const split = line.indexOf(' ')
      const route = line.slice(0, split)
      assert.equal(route, 'v3/' + routes[calls++])
      const result = env.mobile('/pilot/' + route, JSON.parse(line.slice(split + 1)), env.windows)
      if (route === 'v3/wait') {
        const received = await env.sendText(env.phone)
        assert.ok(received.json().text === '来自电脑的测试')
        assert.ok((await received.ack()).ok)
        assert.ok((await env.sendText(env.phone, '来自手机的测试')).json().published)
      }
      const res = await result
      assert.equal(res.status, 200)
      child.stdin.write(([3,7].includes(calls) ? 'lost' : res.text()) + '\n')
    }
    assert.equal((await exit)[0], 0)
    assert.ok(done && calls === routes.length)
  })
}

if (process.env.CLIPBRIDGE_WAIT_TEST === '1') {
  test('Resident idle HTTPS wait survives five-second socket timeout', {timeout:30000}, async t => {
    const e = await textFixture(t,'resident')
    const cursor = (await e.mobile('/pilot/v3/state',{},e.windows)).json()
    const start = performance.now()
    const response = await e.mobile('/pilot/v3/wait',cursor,e.windows)
    assert.equal(response.status,200)
    assert.deepEqual(response.json(),cursor)
    assert.ok(performance.now()-start >= 19500)
  })
}

test('Resident v3: changing phone input after a lost pull does not drop the delivery', options, async t => {
  const e = await textFixture(t,'resident')
  await e.sendText(e.windows,'desktop')
  assert.equal((await e.sendText(e.phone)).json().text,'desktop')
  const retry = await e.sendText(e.phone,'new phone text')
  assert.equal(retry.json().text,'desktop')
  assert.ok((await retry.ack()).ok)
  assert.equal((await e.sendText(e.windows)).json().text,'new phone text')
})
