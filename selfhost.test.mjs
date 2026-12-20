import test from 'node:test'
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { mkdtempSync, mkdirSync, copyFileSync, writeFileSync, rmSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { request } from 'node:http'
import { request as secureRequest } from 'node:https'
import { digest, serviceOrigin } from './pairing.mjs'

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
    for (const file of ['pilot.mjs', 'pairing.mjs', 'pair.html', 'cloud.mjs', 'cloud-client.mjs',
      'cloud-keys.mjs', 'relay.mjs', 'history.mjs', 'text-session.mjs', 'resident.mjs'])
      copyFileSync(file, join(cwd, file))
    mkdirSync(join(cwd, 'pilot-private'))
    writeFileSync(join(cwd, 'pilot-private/windows.id'), 'cbw1-' + digest(owner))
    const origin = 'https://sync.example.org:9443'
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
    assert.equal((await post('pair/revoke', {}, owner)).status, 200)
    await start()
    assert.equal((await history()).status, 401)
  })
