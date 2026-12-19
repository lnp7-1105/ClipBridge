import {
  createCipheriv, createDecipheriv, createHmac, hkdfSync, randomBytes, randomUUID
} from 'node:crypto'
import { WINDOW } from './relay.mjs'

// Test clients share a pre-provisioned random root. No key is sent to the relay.
export function codec(root) {
  const derive = purpose => hkdfSync('sha256', root, Buffer.alloc(0), 'clip-lab/' + purpose, 32)
  const encryption = derive('encryption')
  const dedup = derive('dedup')
  const aad = ({ source, tag }) => Buffer.from(JSON.stringify([1, source, tag]))
  return {
    seal(text, source, keep) {
      const nonce = randomBytes(12)
      const tag = keep ? createHmac('sha256', dedup).update(text).digest('hex') : null
      const cipher = createCipheriv('aes-256-gcm', encryption, nonce)
      cipher.setAAD(aad({ source, tag }))
      const data = Buffer.concat([cipher.update(text, 'utf8'), cipher.final()])
      return { source, tag, nonce, data, auth: cipher.getAuthTag() }
    },
    open(packet) {
      const { nonce, data, auth } = packet
      if (nonce.length !== 12 || auth.length !== 16) throw Error('invalid envelope')
      const cipher = createDecipheriv('aes-256-gcm', encryption, nonce)
      cipher.setAAD(aad(packet))
      cipher.setAuthTag(auth)
      return Buffer.concat([cipher.update(data), cipher.final()]).toString('utf8')
    }
  }
}

// Models protected local state across actions. Never store the live request,
// its ciphertext or the reply here. This object stays in the lab process.
class DeviceState {
  #localKey = randomBytes(32)
  #seen = new Set()
  seq = 0
  pending = null
  baseline = null

  constructor(id, relay, root, now) {
    this.id = id
    this.channel = relay.connect(id)
    this.codec = codec(root)
    this.now = now
  }

  fingerprint(text) {
    return createHmac('sha256', this.#localKey).update('text\0').update(text).digest('hex')
  }

  // Only called after GCM authentication. The nonce and authentication tag
  // identify this envelope even if the relay changes its version or timestamp.
  remember({ nonce, auth }, { recall = false } = {}) {
    const id = createHmac('sha256', this.#localKey).update('packet\0')
      .update(nonce).update(auth).digest('hex')
    if (this.#seen.has(id)) {
      if (!recall) return false
      this.#seen.delete(id)
    }
    this.#seen.add(id)
    if (this.#seen.size > 128) this.#seen.delete(this.#seen.values().next().value)
    return true
  }
}

export class Device {
  #state
  #pending = null

  static slot(id, relay, root, now = Date.now) {
    const state = new DeviceState(id, relay, root, now)
    return { open: () => new Device(state) }
  }

  constructor(id, relay, root, now = Date.now) {
    this.#state = id instanceof DeviceState ? id : new DeviceState(id, relay, root, now)
  }

  get hasPending() {
    return this.#state.pending !== null
  }

  // Local clipboard is supplied only at action time. No assumed iPhone timestamp.
  // "ordinary" requires a positive decision by the caller, never inferred here.
  begin(text, { mode = 'manual', kind = 'unknown', resend = false } = {}) {
    const state = this.#state
    if (state.pending) throw Error('finish pending operation first')
    if (!['manual', 'auto', 'pull'].includes(mode)) throw Error('invalid mode')
    if (typeof text !== 'string') throw Error('text required')
    const before = state.fingerprint(text)
    const outgoing = mode !== 'pull' && text !== '' &&
      (before !== state.baseline || (mode === 'manual' && resend))
    if (mode === 'auto' && (!outgoing || kind !== 'ordinary')) return null
    const packet = outgoing ? state.codec.seal(text, state.id, kind === 'ordinary') : null
    const started = state.now()
    const intent = { seq: ++state.seq, op: randomUUID(), before, mode }
    const request = {
      seq: intent.seq, op: intent.op, receive: mode !== 'auto', packet
    }
    state.pending = intent
    this.#pending = { request, started, intent }
    return true
  }

  // Claim the pending sequence by replacing its local ownership token.
  // A skipped transaction returns the original result if already committed.
  recover(current) {
    const state = this.#state
    if (!state.pending) return current
    const intent = { ...state.pending }
    const request = { seq: intent.seq, op: intent.op, packet: null, skip: true }
    state.pending = intent
    this.#pending = { request, started: state.now(), intent }
    return this.finish(this.deliver(), current)
  }

  #owned() {
    if (!this.#pending || this.#pending.intent !== this.#state.pending)
      throw Error('no pending operation owned by this run')
    return this.#pending
  }

  // Split delivery and application so the tests can drop a response.
  deliver() {
    const { request, started } = this.#owned()
    const sent = this.#state.now()
    if (sent - started >= WINDOW) {
      // Resolve an uncertain commit by retrying with NO payload. If it never
      // arrived, skip this sequence rather than submitting stale content.
      request.packet = null
      request.skip = true
    }
    return { ...this.#state.channel.transact(request), sent }
  }

  finish(reply, current) {
    const state = this.#state
    const { intent: { before, mode }, request } = this.#owned()
    if (reply.op !== request.op || reply.sent === undefined) throw Error('unexpected reply')
    this.#pending = null
    state.pending = null
    if (reply.published) state.baseline = before
    // Desktop publishes without taking the previous value. Do not overwrite
    // anything the user copied while the request was in flight.
    if (!reply.row || mode === 'auto') return current
    const elapsed = state.now() - reply.sent
    if (!(elapsed >= 0 && elapsed < reply.remaining && reply.remaining <= WINDOW)) return current
    const packet = reply.row.packet
    const received = state.codec.open(packet)
    if (packet.source === state.id || !state.remember(packet) || state.fingerprint(current) !== before)
      return current
    state.baseline = state.fingerprint(received)
    return received
  }

  sync(text, options) {
    if (!this.begin(text, options)) return text
    return this.finish(this.deliver(), text)
  }

  #openHistory(packet) {
    // A temporary message is valid ciphertext, but never a valid history row.
    // The GCM check also prevents attaching a fabricated history tag.
    if (typeof packet?.tag !== 'string' || !/^[0-9a-f]{64}$/.test(packet.tag))
      throw Error('invalid history packet')
    return this.#state.codec.open(packet)
  }

  history(limit = 20) {
    return this.#state.channel.history(limit).map(({ at, version, packet }) => ({
      at, version, source: packet.source, text: this.#openHistory(packet)
    }))
  }

  recall(version) {
    const state = this.#state
    if (state.pending) throw Error('pending exchange')
    const item = state.channel.lookup(version)
    if (!item || item.version !== version) throw Error('no longer available')
    const text = this.#openHistory(item.packet)
    state.remember(item.packet, { recall: true })
    state.baseline = state.fingerprint(text)
    return text
  }
}
