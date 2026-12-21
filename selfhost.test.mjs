import test from 'node:test'
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { mkdtempSync, mkdirSync, copyFileSync, renameSync, writeFileSync, rmSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { request } from 'node:http'
import { request as secureRequest } from 'node:https'
import { connectionLinks, pendingComputers, savedOwner } from './enrollment.mjs'
import { digest, serviceOrigin } from './pairing.mjs'

test('initial connection links rotate, expire at the deadline, and work only once', () => {
  let now = 0
  const links = connectionLinks(() => now)
  const issue = () => links.issue('https://sync.example.org').split('#cb-connect=')[1]
  const first = issue()
  const second = issue()
  assert.ok(!links.consume(first))
  assert.ok(!links.consume(second + 'x'))
  now += 900_000
  assert.ok(!links.consume(second))
  const fresh = issue()
  now += 899_999
  assert.ok(links.consume(fresh))
  assert.ok(!links.consume(fresh))
})

test('pending computer approvals expire, are bounded, and reject ambiguous numbers', () => {
  let now = 0
  const queue = pendingComputers(() => now)
  const a = 'a'.repeat(64)
  const id = a.slice(0, 12)
  assert.ok(queue.offer(a))
  assert.ok(queue.offer(a))
  assert.equal(queue.list().length, 1)
  const { reference } = queue.list()[0]
  assert.equal(queue.match(id, reference), a)
  assert.ok(queue.offer(id + 'f'.repeat(52)))
  assert.equal(queue.match(id, reference), null)
  now += 90_000
  assert.equal(queue.match(id, reference), null)
  assert.deepEqual(queue.list(), [])
  assert.ok(queue.offer(a))
  assert.equal(queue.match(id, reference), null)
  queue.clear()
  for (let i = 0; i < 32; i++) assert.ok(queue.offer(digest(String(i))))
  assert.equal(queue.offer(a), false)
})

test('new owner takes precedence over legacy registration, corrupt state fails closed', t => {
  const dir = mkdtempSync(join(tmpdir(), 'enroll-test-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const old = join(dir, 'legacy')
  const origin = 'https://cb.test'
  const saved = () => savedOwner(dir, old, origin)
  assert.equal(saved(), null)
  writeFileSync(old, 'cbw1-' + 'a'.repeat(64))
  assert.equal(saved(), null)
  const grant = join(dir, 'phone.sha256')
  writeFileSync(grant, digest(origin + '\n' + 'a'.repeat(64)) + ':' + 'c'.repeat(64))
  assert.equal(saved(), 'a'.repeat(64))
  assert.equal(savedOwner(dir, old, 'https://other.test'), null)
  const file = join(dir, 'windows.id')
  writeFileSync(file, 'cbw1-' + 'b'.repeat(64))
  assert.equal(saved(), 'b'.repeat(64))
  writeFileSync(file, '')
  assert.throws(saved)
  rmSync(file)
  writeFileSync(grant, 'revoked')
  assert.equal(saved(), null)
  rmSync(grant)
  assert.equal(saved(), null)
})

test('canonical HTTPS origin, no URL decoration or ambiguous ports', () => {
  assert.equal(serviceOrigin('https://Sync.Example.org:443/'), 'https://sync.example.org')
  assert.equal(serviceOrigin('https://a.test:65535'), 'https://a.test:65535')
  for (const value of [undefined, 'http://a.test', 'https://user@a.test', 'https://a.test:0',
    'https://a.test:0443', 'https://a.test:65536', 'https://a.test/path', 'https://a.test?x',
    'https://a.test#x', 'https://a.test\n', 'https://a.test.', 'https://a..test',
    'https://127.0.0.1', 'https://a-.test', 'https://' + 'a'.repeat(64) + '.test'])
    assert.throws(() => serviceOrigin(value))
})

test('proxy CLI requires an explicit HTTPS origin and loopback binding', () => {
  for (const [host, origin] of [['0.0.0.0', 'https://a.test'], ['10.0.0.1', 'https://a.test'],
    ['127.0.0.1', ''], ['127.0.0.1', 'http://a.test']]) {
    const r = spawnSync(process.execPath, ['pilot.mjs', 'serve-proxy', host],
      { env: { CLIPBRIDGE_ORIGIN: origin }, timeout: 3000 })
    assert.equal(r.status, 1)
  }
})

// Opt in only on an isolated test host with TCP 8443 available.
test('proxy CLI pairing, exchange, history, restart, separation and revocation',
  { skip: process.env.CLIPBRIDGE_LOOPBACK_TEST !== '1', timeout: 15000 }, async t => {
    const cwd = mkdtempSync(join(tmpdir(), 'clipbridge-test-'))
    const owner = randomBytes(32).toString('hex')
    let child, proxy
    const stop = async () => {
      if (child && child.exitCode === null && !child.signalCode) {
        child.kill()
        await once(child, 'exit')
      }
    }
    t.after(async () => {
      await stop()
      if (proxy && proxy.exitCode === null && !proxy.signalCode) {
        proxy.kill()
        await once(proxy, 'exit')
      }
      rmSync(cwd, { recursive: true, force: true })
    })
    for (const file of ['pilot.mjs', 'enrollment.mjs', 'pairing.mjs', 'pair.html', 'cloud.mjs', 'cloud-client.mjs',
      'cloud-keys.mjs', 'relay.mjs', 'history.mjs', 'text-session.mjs', 'resident.mjs'])
      copyFileSync(file, join(cwd, file))
    mkdirSync(join(cwd, 'pilot-private'))
    const localAdmin = process.platform !== 'win32'
    writeFileSync(join(cwd, 'pilot-private/windows.id'), localAdmin ? '' : 'cbw1-' + digest(owner))
    const approve = (input, expectedStatus = 0) => {
      const r = spawnSync(process.execPath, ['enrollment.mjs'], {
        cwd, input: input + '\n', timeout: 2500, encoding: 'utf8'
      })
      assert.equal(r.status, expectedStatus)
      return r.stdout + r.stderr
    }
    const origin = 'https://sync.example.org:9443'
    const issue = () => {
      const r = spawnSync(process.execPath, ['enrollment.mjs', 'issue'], {
        cwd, env: {}, timeout: 3500, encoding: 'utf8'
      })
      assert.equal(r.status, 0)
      assert.ok(!r.stderr)
      if (!r.stdout) return null
      const [base, link] = r.stdout.split('/#cb-connect=')
      assert.ok(base === origin && /^[a-zA-Z0-9_-]{43}$/.test(link))
      return link
    }
    const binary = process.env.CLIPBRIDGE_TEST_CADDY
    let tls
    if (binary) {
      // No external DNS, ACME or system trust changes. Only test the local proxy.
      const pem = spawnSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt',
        'ec_paramgen_curve:prime256v1', '-nodes', '-keyout', 'test.key', '-out', 'test.crt',
        '-days', '1', '-subj', '/CN=sync.example.org', '-addext', 'subjectAltName=DNS:sync.example.org'],
      { cwd, stdio: 'ignore' })
      assert.equal(pem.status, 0)
      const template = readFileSync('Caddyfile', 'utf8')
      assert.equal(template.split('{$CLIPBRIDGE_DOMAIN} {').length, 2)
      const config = template.replace('admin off', 'admin off\n\tauto_https off')
        .replace('{$CLIPBRIDGE_DOMAIN} {',
          'https://sync.example.org:9443 {\n\tbind 127.0.0.1\n\ttls test.crt test.key')
      writeFileSync(join(cwd, 'Caddyfile'), config)
      proxy = spawn(binary, ['run', '--config', 'Caddyfile'], {
        cwd, env: { HOME: cwd, XDG_CONFIG_HOME: cwd, XDG_DATA_HOME: cwd },
        stdio: ['ignore', 'ignore', 'pipe']
      })
      let output = ''
      for await (const data of proxy.stderr.iterator({ destroyOnReturn: false })) {
        output += data.toString()
        if (output.includes('serving initial configuration')) break
      }
      assert.ok(output.includes('serving initial configuration'))
      proxy.stderr.resume()
      tls = { ca: readFileSync(join(cwd, 'test.crt')), servername: 'sync.example.org' }
    }
    const start = async (address = origin) => {
      await stop()
      child = spawn(process.execPath, ['pilot.mjs', 'serve-proxy'], {
        cwd, env: { CLIPBRIDGE_ORIGIN: address }, stdio: ['ignore', 'pipe', 'ignore']
      })
      await Promise.race([once(child.stdout, 'data'), once(child, 'exit').then(() => {
        throw Error('test server could not start')
      })])
    }
    const post = (route, body, credential, from) => new Promise((resolve, reject) => {
      const send = tls ? secureRequest : request
      const req = send({ ...tls, host: '127.0.0.1', port: tls ? 9443 : 8443, path: '/pilot/' + route, method: 'POST',
        headers: { 'Content-Type': from ? 'application/x-www-form-urlencoded' : 'application/json',
          Host: 'sync.example.org:9443',
          'X-Forwarded-Host': 'untrusted.example.org',
          ...(from && { Origin: from }), ...(credential && { Authorization: 'Bearer ' + credential }) }
      }, res => {
        let data = ''
        res.setEncoding('utf8').on('data', chunk => { data += chunk })
        res.on('end', () => resolve({ status: res.statusCode, data, json: () => JSON.parse(data) }))
      })
      req.on('error', reject)
      req.end(from ? new URLSearchParams({ ticket: body.ticket, pin: body.pin }).toString() : JSON.stringify(body))
    })
    await start()
    assert.deepEqual((await post('health', {})).json(), { service: 'clipbridge', version: '1.0', origin })
    if (localAdmin) {
      assert.equal((await post('pair/status', {}, owner)).status, 202)
      assert.equal((await post('pair/invite', {}, owner)).status, 401)
      assert.equal((await post('v3/state', {}, owner)).status, 401)
      assert.equal((await post('approve', {}, owner)).status, 401)
      assert.ok(approve('n').includes('已取消'))
      const blocked = join(cwd, 'pilot-private/state/windows.id.new')
      mkdirSync(blocked)
      assert.ok(approve('y', 1).includes('登记写入未确认'))
      rmSync(blocked, { recursive: true })
      assert.equal((await post('pair/invite', {}, owner)).status, 401)
      const other = randomBytes(32).toString('hex')
      assert.equal((await post('pair/status', {}, other)).status, 202)
      assert.ok(approve('y').includes('已取消'))
      assert.ok(approve(digest(owner).slice(0, 12)).includes('登记完成'))
      assert.equal((await post('pair/invite', {}, other)).status, 401)
    }
    assert.equal((await post('pair/status', {}, owner)).json().paired, false)
    assert.equal((await post('pair/invite', {}, randomBytes(32).toString('hex'))).status, 401)
    const invite = (await post('pair/invite', {}, owner)).json()
    assert.equal((await post('pair/redeem', invite, null, 'https://untrusted.example.org')).status, 403)
    const config = (await post('pair/redeem', invite, null, origin)).data
    const [server, phone, ...extra] = config.split('\n')
    assert.ok(server === origin && /^[a-f0-9]{64}$/.test(phone) && extra.length === 0)
    const pc = async (path, data = {}) => (await post('v3/' + path, data, owner)).json()
    const { epoch } = await pc('state')
    const { session } = await pc('ready', { epoch })
    assert.ok((await pc('send', { epoch, session, text: '来自电脑' })).published)
    const ready = (await post('v2/ready', {}, phone)).json()
    const response = await post('v2/swap', { session: ready.session, text: '来自手机' }, phone)
    assert.equal(response.json().text, '来自电脑')
    assert.equal((await pc('receive', { epoch, id: (await pc('state')).id })).text, '来自手机')
    const history = () => post('v3/history', {}, phone)
    assert.equal((await history()).json().labels.length, 2)
    for (const version of [1, '1']) {
      const result = await post('v3/recall', { version }, phone)
      assert.deepEqual(result.json(), { version: 1, text: '来自电脑' })
    }
    for (const version of ['01', '+1', '1.0', '1e0', ' 1', '1\n', '9007199254740993', true, [1], null]) {
      assert.equal((await post('v3/recall', { version }, phone)).status, 400)
    }
    assert.ok(!readFileSync(join(cwd, 'pilot-private/state/phone.sha256'), 'utf8').includes(phone))
    await start('https://other.example.org')
    assert.equal((await history()).status, 401)
    await start()
    assert.deepEqual((await history()).json().labels, [])
    if (localAdmin) {
      const other = randomBytes(32).toString('hex')
      const previousInvite = (await post('pair/invite', {}, owner)).json()
      assert.equal((await post('pair/status', {}, other)).status, 202)
      assert.ok(approve('y').includes('登记完成'))
      assert.equal((await history()).status, 401)
      assert.equal((await post('pair/redeem', previousInvite, null, origin)).status, 403)
      assert.equal((await post('pair/invite', {}, owner)).status, 401)
      assert.equal((await post('pair/status', {}, other)).json().paired, false)
      await start()
      assert.equal((await post('pair/status', {}, other)).status, 200)
      assert.equal((await post('pair/status', {}, owner)).status, 202)
      assert.ok(approve('y').includes('登记完成'))
      assert.equal((await history()).status, 401)
    }
    assert.equal((await post('pair/revoke', {}, owner)).status, 200)
    await start()
    assert.equal((await history()).status, 401)
    if (localAdmin) {
      assert.ok(issue() === null)
      await stop()
      renameSync(join(cwd, 'pilot-private/state'), join(cwd, 'old-state'))
      await start()
      const stale = issue()
      await start()
      const connect = (link, pc) => post('pair/connect', { link }, pc)
      assert.equal((await connect(stale, owner)).status, 403)
      const rotated = issue()
      const link = issue()
      assert.equal((await connect(rotated, owner)).status, 403)
      assert.equal((await connect(link)).status, 401)
      assert.equal((await post('pair/connect', { link, extra: true }, owner)).status, 400)
      const computers = [owner, randomBytes(32).toString('hex')]
      const results = await Promise.all(computers.map(async pc => (await connect(link, pc)).status))
      const winner = computers[results.indexOf(200)]
      const loser = computers[results.indexOf(403)]
      assert.ok(winner && loser)
      assert.equal((await connect(link, winner)).status, 403)
      assert.ok(issue() === null)
      assert.equal((await post('pair/invite', {}, loser)).status, 401)
      assert.equal((await post('pair/status', {}, winner)).json().paired, false)
      const invite = (await post('pair/invite', {}, winner)).json()
      assert.equal((await post('pair/redeem', invite, null, origin)).status, 200)
      await start()
      assert.equal((await post('pair/status', {}, winner)).json().paired, true)
      assert.equal((await connect(link, loser)).status, 403)
    }
  })
