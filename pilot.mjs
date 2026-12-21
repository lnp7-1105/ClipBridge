// Mutually exclusive sample and temporary-text pilots. No public CloudLab routes.
import { createServer } from 'node:https'
import { createServer as createLoopbackServer } from 'node:http'
import { randomBytes } from 'node:crypto'
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { isIPv4 } from 'node:net'
import { pathToFileURL } from 'node:url'
import { CloudLab } from './cloud.mjs'
import { CloudClient, post } from './cloud-client.mjs'
import { digest, pairing, phoneStore, pilotOrigin, serviceOrigin, showPair } from './pairing.mjs'
import { temporarySession } from './text-session.mjs'
import { adminSocket, pendingComputers, savedOwner } from './enrollment.mjs'

export const samples = ['CB-A', 'CB-B', 'CB-C']
export const lifetime = 20 * 60_000
const privateFile = name => new URL('./pilot-private/' + name, import.meta.url)

export function access(name) {
  const value = readFileSync(privateFile(name + '.access'), 'ascii')
  if (!/^[a-f0-9]{64}$/.test(value)) throw Error('invalid access file')
  return value
}

function endpoint(cloud, grant, now) {
  let current, written, remaining
  const client = new CloudClient(request => {
    const result = cloud.request(request)
    if (request.path === '/v1/exchange') remaining = JSON.parse(result.body).remainingMs
    return result
  }, grant.token, {
    read: () => current,
    write: value => { written = value }
  }, now)

  return (route, body) => {
    if (!body || typeof body !== 'object' || Array.isArray(body)) return
    const keys = Object.keys(body)
    if (route === '/pilot/history' && !keys.length) return client.history()
    current = ''
    written = ''
    remaining = 0
    try {
      if (route === '/pilot/recall' && keys.length === 1 && Number.isSafeInteger(body.version)
        && body.version > 0) {
        client.recall(body.version)
      } else if (route === '/pilot/swap' && keys.length === 1 && samples.includes(body.sample)) {
        current = body.sample
        client.exchange({ kind: 'ordinary' })
      } else if (route === '/pilot/pull' && !keys.length) {
        client.exchange({ mode: 'pull' })
      } else return
      return { sample: written, remainingMs: remaining }
    } finally {
      current = written = ''
    }
  }
}

function sampleSession(now) {
  const cloud = new CloudLab({ now, confirmOrdinary: text => samples.includes(text) })
  const send = req => cloud.request(req)
  const owner = post(send, '/v1/register', { platform: 'Windows' })
  const clients = { windows: endpoint(cloud, owner, now) }
  let phone
  function resetPhone() {
    const { invite } = post(send, '/v1/invite', {}, owner.token)
    const next = post(send, '/v1/join', { platform: 'iPhone' }, invite)
    if (phone) post(send, '/v1/revoke', { id: phone.id }, owner.token)
    phone = next
    clients.iphone = endpoint(cloud, phone, now)
  }
  resetPhone()
  return { handle: (role, path, body) => clients[role](path, body), resetPhone }
}

// Only exact exchange paths are observable. Never retain request data, pairing
// operations, URLs, headers, or a caller's claim about its device type.
const stages = new Map([
  ['/pilot/v2/ready', 'ready'], ['/pilot/v2/swap', 'swap'],
  ['/pilot/v2/pull', 'pull'], ['/pilot/v2/ack', 'ack'],
  ['/pilot/v3/history', 'history'], ['/pilot/v3/recall', 'recall'],
  ...['swap', 'pull', 'history', 'recall'].map(name => ['/pilot/' + name, 'legacy'])
])

function authJournal(start, now, duration) {
  const groups = { windows: [], iphone: [], unknown: [] }
  let seq = 0
  function sweep() {
    const elapsedMs = now() - start
    for (const group of Object.values(groups)) {
      while (group.length && (elapsedMs >= duration || elapsedMs - group[0].atMs >= 300000)) group.shift()
    }
    return elapsedMs
  }
  return {
    sweep,
    observe(req, res, role, validFormat) {
      const stage = stages.get(req.url)
      if (!stage) return
      const atMs = sweep()
      if (atMs >= duration) return
      const device = role || 'unknown'
      const auth = role ? 'ok' : req.headers.authorization === undefined ? 'missing'
        : validFormat ? 'unrecognized' : 'malformed'
      const event = { seq: ++seq, atMs, stage, device, auth, status: 0, delivery: 'pending' }
      const group = groups[device]
      if (group.length === 32) group.shift()
      group.push(event)
      // Callbacks can only update this event, even if the pairing is replaced.
      res.once('finish', () => { event.delivery = 'finished' })
      res.once('close', () => { if (event.delivery !== 'finished') event.delivery = 'closed' })
      return event
    },
    snapshot() {
      const elapsedMs = sweep()
      return { elapsedMs, events: Object.values(groups).flat().sort((a, b) => a.seq - b.seq) }
    }
  }
}

export function pilotServer(tls, ownerHash, store, now = Date.now, origin = pilotOrigin, mode = 'samples', directory) {
  if (!['resident', 'text', 'samples'].includes(mode)) throw Error('unknown pilot mode')
  origin = serviceOrigin(origin)
  const start = now()
  const resident = mode === 'resident'
  const duration = resident ? Infinity : lifetime
  const pending = resident && directory ? pendingComputers(now) : null
  let admin
  let devices = pending && ownerHash === null ? null : pairing(ownerHash, store, now, start + duration)
  const temporary = mode !== 'samples'
  let session, journal = null
  function resetText() {
    journal = authJournal(start, now, duration)
    session?.close?.()
    session = temporarySession(now, { resident })
  }
  if (temporary) resetText()
  else session = sampleSession(now)
  const utf8 = new TextDecoder('utf-8', { fatal: true })
  let bucket = start
  const counts = new Map()
  const listen = tls === null ? createLoopbackServer : createServer
  const server = listen({ ...tls, minVersion: 'TLSv1.2', maxHeaderSize: 4096,
    requestTimeout: 5000, headersTimeout: 5000 }, async (req, res) => {
    res.setHeader('Cache-Control', 'no-store')
    res.setHeader('Referrer-Policy', 'no-referrer')
    res.setHeader('X-Content-Type-Options', 'nosniff')
    res.setHeader('Connection', 'close')
    const current = journal
    let event
    const finish = (status, value = { error: 'rejected' }) => {
      if (event) {
        event.status = status
        if (status === 200 && (event.stage === 'swap' || event.stage === 'pull')) {
          event.published = value.published === true
          event.returned = typeof value.text === 'string' && value.text.length > 0
        }
      }
      res.writeHead(status, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify(value))
    }
    try {
      if (now() - bucket >= 60000) { counts.clear(); bucket = now() }
      const auth = /^Bearer ([a-f0-9]{64})$/.exec(req.headers.authorization || '')
      const hash = auth && digest(auth[1])
      const role = devices?.role(hash)
      event = current?.observe(req, res, role, !!auth)
      const landing = req.method === 'GET' && req.url === '/pilot/pair'
      const redeem = req.method === 'POST' && req.url === '/pilot/pair/redeem'
      const inspecting = temporary && req.url === '/pilot/v2/diagnostics'
      const caller = role || 'anonymous'
      const quota = landing ? 'landing' : redeem ? 'redeem' : inspecting ? 'diagnostics-' + caller : caller
      const count = (counts.get(quota) || 0) + 1
      counts.set(quota, count)
      // Separate pairing budgets exceed the edge's 8 new connections/s + burst.
      // The ticket itself is additionally limited to five PIN attempts.
      if (count > (landing || redeem ? 600 : inspecting ? 30 : 120)) return finish(429)
      if (now() - start >= duration) return finish(401)
      if (resident && req.url === '/pilot/health' && req.method === 'POST'
          && req.headers.authorization === undefined)
        return finish(200, { service: 'clipbridge', version: '1.0', origin })
      if (landing) return showPair(res)
      if (req.method !== 'POST') return finish(405)
      const applying = pending && !role && auth && req.url === '/pilot/pair/status'
      const connecting = admin && auth && req.url === '/pilot/pair/connect'
      if (redeem) {
        if (!devices) return finish(403)
        if (req.headers.origin !== origin || req.headers.authorization !== undefined) return finish(403)
        if (!/^application\/x-www-form-urlencoded(?:;\s*charset=utf-8)?$/i.test(req.headers['content-type'] || ''))
          return finish(415)
      } else {
        if (!role && !applying && !connecting) return finish(401)
        if (!/^application\/json(?:;\s*charset=utf-8)?$/i.test(req.headers['content-type'] || ''))
          return finish(415)
      }
      // Bound authenticated uploads by wire bytes; control requests stay small.
      const upload = req.url === '/pilot/v2/swap' || req.url === '/pilot/v3/send'
      const limit = resident && upload ? 1024 * 1024
        : temporary && req.url === '/pilot/v2/swap' ? 16 * 1024 : 256
      if (Number(req.headers['content-length']) > limit) return finish(413)
      const chunks = []
      let length = 0
      for await (const chunk of req) {
        length += chunk.length
        if (length > limit) return finish(413)
        chunks.push(chunk)
      }
      if (now() - start >= duration) return finish(401)
      const raw = Buffer.concat(chunks, length)
      if (connecting) {
        if (current !== journal || devices) return finish(403)
        const data = JSON.parse(utf8.decode(raw))
        if (!data || Object.keys(data).length !== 1) return finish(400)
        const accepted = admin.redeem(hash, data.link)
        if (accepted === 'storage-error') return finish(503)
        return accepted ? finish(200, { registered: true }) : finish(403)
      }
      if (applying) {
        if (current !== journal || raw.toString('utf8') !== '{}') return finish(401)
        return pending.offer(hash) ? finish(202, { pending: true }) : finish(429)
      }
      if (redeem) {
        if (current !== journal) return finish(403)
        const form = new URLSearchParams(raw.toString('utf8'))
        const ticket = form.get('ticket'), pin = form.get('pin')
        if (form.size !== 2 || !/^[\w-]{32}$/.test(ticket) || !/^\d{6}$/.test(pin)) return finish(400)
        let grant
        try { grant = devices.redeem(ticket, pin) }
        catch (error) {
          // Storage can fail after the old phone has already lost access.
          if (temporary) resetText()
          throw error
        }
        if (!grant) {
          res.writeHead(403, { 'Content-Type': 'text/plain; charset=utf-8' })
          return res.end('配对未完成。请核对确认码并重新扫码。')
        }
        if (temporary) resetText()
        else session.resetPhone()
        counts.delete('iphone')
        res.writeHead(200, { 'Content-Type': 'application/octet-stream',
          'Content-Disposition': 'attachment; filename="iphone.access"' })
        return res.end(resident ? origin + '\n' + grant : grant)
      }
      if (devices.role(hash) !== role) return finish(401)
      // A slow preflight or admin request cannot affect a replacement pairing.
      if (current !== journal) return finish(inspecting ? 403 : 400)
      const body = JSON.parse(utf8.decode(raw))
      if (inspecting) {
        if (role !== 'windows' ||
            req.headers['x-clipbridge-diagnostics'] !== 'auth-v1') return finish(403)
        if (!body || typeof body !== 'object' || Array.isArray(body) || Object.keys(body).length)
          return finish(400)
        return finish(200, current.snapshot())
      }
      if (req.url === '/pilot/pair/invite' || req.url === '/pilot/pair/revoke' ||
          req.url === '/pilot/pair/status') {
        if (role !== 'windows') return finish(403)
        if (!body || typeof body !== 'object' || Array.isArray(body) || Object.keys(body).length)
          return finish(400)
        if (req.url === '/pilot/pair/invite') {
          const invite = devices.invite()
          return invite ? finish(200, invite) : finish(409)
        }
        if (req.url === '/pilot/pair/status') return finish(200, devices.status())
        try { devices.revoke() }
        finally { if (temporary) resetText() }
        return finish(200, { revoked: true })
      }
      if (resident && req.url.startsWith('/pilot/v3/')) {
        if (role !== 'windows' && role !== 'iphone') return finish(403)
        if (role === 'iphone' && !['/pilot/v3/history', '/pilot/v3/recall'].includes(req.url))
          return finish(403)
        if (req.url === '/pilot/v3/wait') {
          if (role !== 'windows') return finish(403)
          return session.wait(body, res, (status, result) => {
            if (current !== journal) return finish(409)
            finish(status, result)
          })
        }
      }
      const result = session.handle(role, req.url, body)
      if (!result) return finish(400)
      finish(200, result)
    } catch {
      if (!res.headersSent && !res.destroyed) finish(400)
    }
  })
  server.setTimeout(5000, socket => socket.destroy())
  if (pending) server.once('listening', () => {
    admin = adminSocket(directory, ownerHash, pending, (hash, commit) => {
      const next = phoneStore(directory, digest(origin + '\n' + hash))
      // Invalidate the old grant durably, even if the same PC returns later.
      try {
        if (devices) devices.revoke()
        else next.save(null)
      } finally {
        resetText()
      }
      const replacement = pairing(hash, next, now, Infinity)
      commit()
      devices = replacement
      counts.delete('windows')
      counts.delete('iphone')
    }, origin, now)
    server.once('close', () => admin.close())
  })
  if (temporary) {
    // Expiry is enforced synchronously on reads, even if the idle sweep is late.
    const timer = setInterval(() => { session?.sweep(); journal?.sweep() }, 1000).unref()
    server.once('close', () => { clearInterval(timer); session = null; journal = null })
  }
  return server
}

export function prepareWindows() {
  mkdirSync(privateFile(''), { mode: 0o700, recursive: true })
  try {
    writeFileSync(privateFile('windows.access'), randomBytes(32).toString('hex'), { mode: 0o600, flag: 'wx' })
  } catch (e) { if (e.code !== 'EEXIST') throw e }
  const id = 'cbw1-' + digest(access('windows'))
  try { writeFileSync(privateFile('windows.id'), id, { mode: 0o600, flag: 'wx' }) }
  catch (e) {
    if (e.code !== 'EEXIST' || readFileSync(privateFile('windows.id'), 'utf8') !== id) throw e
  }
}

function main() {
  if (process.argv[2] === 'prepare') {
    prepareWindows()
    console.log('已准备 Windows 授权文件和登记指纹。')
    return
  }
  const proxy = process.argv[2] === 'serve-proxy'
  const mode = new Map([['start', 'samples'], ['start-text', 'text'], ['serve-text', 'resident'],
    ['serve-proxy', 'resident']]).get(process.argv[2])
  if (!mode) throw Error()
  const host = process.argv[3] || '127.0.0.1'
  if (proxy && host !== '127.0.0.1') throw Error()
  if (!isIPv4(host) || !/^(127\.0\.0\.1$|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/.test(host))
    throw Error()
  const origin = serviceOrigin(process.env.CLIPBRIDGE_ORIGIN || (mode !== 'resident' && pilotOrigin))
  const directory = process.env.STATE_DIRECTORY || join(process.cwd(), 'pilot-private', 'state')
  mkdirSync(directory, { recursive: true, mode: 0o700 })
  const localAdmin = mode === 'resident' && process.platform !== 'win32'
  let ownerHash
  if (localAdmin) ownerHash = savedOwner(directory, privateFile('windows.id'), origin)
  else {
    const id = readFileSync(privateFile('windows.id'), 'utf8')
    if (!/^cbw1-[a-f0-9]{64}$/.test(id)) throw Error()
    ownerHash = id.slice(5)
  }
  // Text lifetimes are relative to this process, independent of clock adjustments.
  const now = mode !== 'samples' ? () => Math.floor(performance.now()) : Date.now
  const registration = mode === 'resident' ? digest(origin + '\n' + ownerHash) : ownerHash
  const server = pilotServer(proxy ? null : {
    key: readFileSync(privateFile('server.key')), cert: readFileSync(privateFile('chain.pem'))
  }, ownerHash, ownerHash ? phoneStore(directory, registration) : null, now, origin, mode,
  localAdmin ? directory : undefined)
  server.on('error', () => { console.error('无法启动联调监听。'); process.exitCode = 1 })
  server.listen(8443, host, () => {
    if (mode === 'resident') return console.log('五分钟临传已启动，常驻运行。')
    console.log(mode === 'text' ? '五分钟临传已启动，20 分钟后停止。' : '联调已启动。仅允许固定样例，20 分钟后停止。')
    setTimeout(() => server.close(), lifetime).unref()
  })
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { main() } catch { console.error('请检查启动参数、私有目录、证书和授权文件。'); process.exitCode = 1 }
}
