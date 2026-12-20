// JSON boundary after TLS termination, for synthetic requests only. No listener.
// The injected Map models durable storage. Volatile state must never be serialized.
import { createHash, randomBytes, randomUUID } from 'node:crypto'
import { MemoryKms } from './cloud-keys.mjs'
import { shortcutList } from './history.mjs'
import { DAY, WINDOW, planExchange } from './relay.mjs'

const PLATFORMS = ['Windows', 'Mac', 'iPhone', 'iPad', 'Android']
const INVITE_MS = 120_000
const TEXT_WINDOW = 5 * 60_000
const LIMIT = 64 * 1024
const headers = Object.freeze({ 'Cache-Control': 'no-store', 'Content-Type': 'application/json' })
const secret = () => randomBytes(32).toString('base64url')
const digest = value => createHash('sha256').update(value).digest('hex')

class Failure extends Error {
  constructor(status, code) {
    super(code)
    this.status = status
  }
}

function requireThat(condition, status = 400, code = 'invalid_request') {
  if (!condition) throw new Failure(status, code)
}

function fields(body, ...names) {
  requireThat(Object.keys(body).every(name => names.includes(name)))
}

function enroll(platform, cursor) {
  requireThat(PLATFORMS.includes(platform))
  const token = secret()
  const id = randomUUID()
  return {
    device: { id, platform, digest: digest(token), seq: 0, cursor },
    grant: { id, token }
  }
}

function readRequest(body) {
  requireThat(typeof body === 'string' && Buffer.byteLength(body) <= 6 * LIMIT + 1024)
  let value
  try { value = JSON.parse(body) } catch { throw new Failure(400, 'invalid_request') }
  requireThat(value && typeof value === 'object' && !Array.isArray(value))
  return value
}

function validateExchange(body) {
  const { seq, op, mode, kind = 'unknown', text } = body
  requireThat(Number.isSafeInteger(seq) && seq > 0 && typeof op === 'string' &&
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(op))
  if (mode === 'pull' || mode === 'skip') {
    fields(body, 'seq', 'op', 'mode')
    return
  }
  fields(body, 'seq', 'op', 'mode', 'kind', 'text')
  requireThat(mode === 'manual' || mode === 'auto')
  requireThat(['ordinary', 'sensitive', 'unknown'].includes(kind))
  requireThat(typeof text === 'string' && text.length && text.isWellFormed())
  requireThat(Buffer.byteLength(text) <= LIMIT, 413, 'too_large')
}

export class CloudLab {
  #db
  #kms
  #now
  #ordinary
  #window
  #invites = new Map()
  #heads = new Map()
  #replies = new Map()

  constructor({ database = new Map(), kms = new MemoryKms(), now = Date.now,
    confirmOrdinary = () => false, temporaryOnly = false } = {}) {
    this.#db = database
    this.#kms = kms
    this.#now = now
    this.#ordinary = temporaryOnly ? () => false : confirmOrdinary
    this.#window = temporaryOnly ? TEXT_WINDOW : WINDOW
  }

  // Also call on an independent timer in a real service. Expiry is enforced
  // before reads even if the scheduled cleanup has not run.
  sweep() {
    const at = this.#now()
    for (const map of [this.#heads, this.#replies]) {
      for (const [id, row] of map) if (at - row.at >= this.#window) map.delete(id)
    }
    for (const [id, invite] of this.#invites) if (at >= invite.until) this.#invites.delete(id)
    for (const [id, group] of this.#db) {
      const history = group.history.filter(row => at - row.at < 30 * DAY)
      if (history.length !== group.history.length) this.#db.set(id, { ...group, history })
    }
    return at
  }

  // No transport, credential, request, or internal exception is reflected on errors.
  request(request) {
    try {
      requireThat(request && typeof request === 'object')
      const { method, path, authorization, body } = request
      requireThat(method === 'POST', 405, 'method_not_allowed')
      const input = readRequest(body)
      const result = this.#dispatch(path, authorization, input)
      return { status: 200, headers, body: JSON.stringify(result) }
    } catch (error) {
      const failure = error instanceof Failure ? error : new Failure(503, 'unavailable')
      return { status: failure.status, headers, body: JSON.stringify({ error: failure.message }) }
    }
  }

  #dispatch(path, authorization, body) {
    const at = this.sweep()
    if (path === '/v1/register') {
      fields(body, 'platform')
      const id = randomUUID()
      const { device, grant } = enroll(body.platform, 0)
      const wrapped = this.#kms.issue(id)
      this.#db.set(id, { id, wrapped, owner: device.id, devices: [device], version: 0, history: [] })
      return grant
    }

    const match = typeof authorization === 'string' && /^Bearer ([a-zA-Z0-9_-]{43})$/.exec(authorization)
    requireThat(match, 401, 'unauthorized')
    const hash = digest(match[1])
    if (path === '/v1/join') {
      fields(body, 'platform')
      const invite = this.#invites.get(hash)
      requireThat(invite, 401, 'unauthorized')
      const group = this.#db.get(invite.group)
      const { device, grant } = enroll(body.platform, group.version)
      this.#db.set(group.id, { ...group, devices: [...group.devices, device] })
      this.#invites.delete(hash)
      return grant
    }

    // Only the credential selects the group and device, never a request field.
    for (const group of this.#db.values()) {
      const device = group.devices.find(d => d.digest === hash)
      if (!device) continue
      if (path === '/v1/exchange') return this.#exchange(group, device, body, at)
      if (path === '/v1/history') return this.#history(group, body)
      if (path === '/v1/recall') return this.#recall(group, body)
      requireThat(device.id === group.owner, 403, 'owner_required')
      if (path === '/v1/invite') {
        fields(body)
        for (const [key, item] of this.#invites) {
          if (item.group === group.id) this.#invites.delete(key)
        }
        const invite = secret()
        this.#invites.set(digest(invite), { group: group.id, until: at + INVITE_MS })
        return { invite, expiresInMs: INVITE_MS }
      }
      if (path === '/v1/devices') {
        fields(body)
        return { devices: group.devices.map(({ id, platform }) => ({ id, platform })) }
      }
      if (path === '/v1/revoke') {
        fields(body, 'id')
        requireThat(body.id !== group.owner)
        const devices = group.devices.filter(d => d.id !== body.id)
        requireThat(devices.length < group.devices.length, 404, 'not_found')
        this.#db.set(group.id, { ...group, devices })
        this.#replies.delete(body.id)
        return { revoked: true }
      }
      throw new Failure(404, 'not_found')
    }
    throw new Failure(401, 'unauthorized')
  }

  #exchange(group, device, body, at) {
    validateExchange(body)
    const { seq, op, mode, kind, text } = body
    const skip = mode === 'skip'
    const request = { seq, op: digest(op), skip, receive: mode !== 'auto' }
    let plan
    try { plan = planExchange(device, request, this.#heads.get(group.id)) }
    catch { throw new Failure(409, 'sequence_conflict') }

    const reply = plan.retry ? this.#replies.get(device.id) : plan.reply
    const sending = !plan.retry && text !== undefined
    const keep = sending && kind === 'ordinary' && this.#ordinary(text) === true
    if (!plan.retry && mode === 'auto') {
      requireThat(['Windows', 'Mac'].includes(device.platform) && keep, 422, 'auto_blocked')
    }

    // Authenticate A and encrypt B before committing the cursor, sequence or history.
    const keys = (reply || sending) && this.#kms.unlock(group)
    const row = reply ? { version: reply.version, source: reply.platform, text: keys.decrypt(reply) } : null
    const version = group.version + Number(sending)
    const incoming = sending && keys.encrypt({
      version, at, source: device.id, platform: device.platform
    }, text, keep)
    if (!plan.retry) {
      const next = { ...device, seq, op: request.op, published: sending, cursor: skip ? device.cursor : version }
      const devices = group.devices.map(d => d === device ? next : d)
      const history = keep
        ? [incoming, ...group.history.filter(h => h.tag !== incoming.tag)]
        : group.history
      // One synchronous durable replacement. Neither live-only bodies nor replies go here.
      this.#db.set(group.id, { ...group, version, devices, history })
      if (sending) this.#heads.set(group.id, incoming)
      if (reply) this.#replies.set(device.id, reply)
      else this.#replies.delete(device.id)
    }
    const age = reply ? this.#now() - reply.at : this.#window
    const remainingMs = age >= 0 && age < this.#window ? this.#window - age : 0
    return { op, published: plan.retry ? device.published : sending,
      row: remainingMs ? row : null, remainingMs }
  }

  #history(group, body) {
    fields(body)
    const rows = group.history.slice(0, 20)
    const keys = this.#kms.unlock(group)
    const { labels, values } = shortcutList(rows.map(row => ({
      source: row.platform, text: keys.decrypt(row), version: row.version
    })), row => row.version)
    return { labels, versions: values }
  }

  #recall(group, body) {
    fields(body, 'version')
    requireThat(Number.isSafeInteger(body.version) && body.version > 0)
    const row = group.history.find(r => r.version === body.version)
    requireThat(row, 404, 'not_found')
    return { version: row.version, text: this.#kms.unlock(group).decrypt(row) }
  }
}
