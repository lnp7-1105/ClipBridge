// Reference for the two shortcut actions, not an installed shortcut. The caller
// supplies a simulated clipboard and transport. No content encryption key here.
import { createHmac, randomBytes, randomUUID } from 'node:crypto'
import { WINDOW } from './relay.mjs'

class RequestFailure extends Error {
  constructor(status) {
    super('request failed (' + status + ')')
    this.status = status
  }
}

export function post(send, path, body, credential) {
  const reply = send({
    method: 'POST', path, body: JSON.stringify(body),
    authorization: credential ? 'Bearer ' + credential : undefined
  })
  if (reply.status !== 200) throw new RequestFailure(reply.status)
  return JSON.parse(reply.body)
}

export class CloudClient {
  #localKey = randomBytes(32)
  #call
  #clipboard
  #now
  #busy = false
  #seq = 0
  #pending = null
  #baseline = null
  #recalled = new Set()

  constructor(send, credential, clipboard, now = Date.now) {
    this.#call = (path, body) => post(send, path, body, credential)
    this.#clipboard = clipboard
    this.#now = now
  }

  #mark(text) {
    return createHmac('sha256', this.#localKey).update(text).digest('hex')
  }

  #exclusive(run) {
    if (this.#busy) throw Error('busy')
    this.#busy = true
    try { return run() } finally { this.#busy = false }
  }

  get hasPending() { return this.#pending !== null }

  // On an uncertain commit, a new action only resolves the old sequence.
  exchange({ mode = 'manual', kind = 'unknown' } = {}) {
    return this.#exclusive(() => {
      if (!['manual', 'auto', 'pull'].includes(mode)) throw Error('bad mode')
      let body
      if (this.#pending) {
        if (mode === 'auto') return
        const { seq, op } = this.#pending
        body = { seq, op, mode: 'skip' }
      } else {
        const text = this.#clipboard.read()
        const before = this.#mark(text)
        const send = mode !== 'pull' && text !== '' && before !== this.#baseline
        if (mode === 'auto' && (!send || kind !== 'ordinary')) return
        const seq = this.#seq + 1
        const op = randomUUID()
        this.#pending = { seq, op, before }
        body = send ? { seq, op, mode, kind, text } : { seq, op, mode: 'pull' }
      }
      const started = this.#now()
      let result
      try {
        result = this.#call('/v1/exchange', body)
      } catch (error) {
        // Only these initial validation failures guarantee no commit. Never
        // discard the original intent on a failed recovery or ambiguous loss.
        if (body.mode !== 'skip' && error instanceof RequestFailure &&
          [400, 413, 422].includes(error.status)) this.#pending = null
        throw error
      }
      const { op, published, row, remainingMs } = result
      if (op !== body.op || typeof published !== 'boolean') throw Error('unexpected reply')
      const { before } = this.#pending
      this.#seq = body.seq
      this.#pending = null
      if (published) this.#baseline = before
      if (!row || this.#recalled.has(row.version)) return
      const elapsed = this.#now() - started
      if (!(elapsed >= 0 && elapsed < remainingMs && remainingMs <= WINDOW)) return
      this.#apply(before, row.text)
    })
  }

  #apply(before, text) {
    if (typeof text !== 'string' || this.#mark(this.#clipboard.read()) !== before) return false
    this.#clipboard.write(text)
    this.#baseline = this.#mark(text)
    return true
  }

  history() {
    return this.#exclusive(() => {
      if (this.#pending) throw Error('pending exchange')
      return this.#call('/v1/history', {})
    })
  }

  recall(version) {
    return this.#exclusive(() => {
      if (this.#pending) throw Error('pending exchange')
      const before = this.#mark(this.#clipboard.read())
      const item = this.#call('/v1/recall', { version })
      if (item.version !== version) throw Error('unexpected version')
      if (!this.#apply(before, item.text)) return
      this.#recalled.delete(version)
      this.#recalled.add(version)
      if (this.#recalled.size > 128) this.#recalled.delete(this.#recalled.values().next().value)
    })
  }
}
