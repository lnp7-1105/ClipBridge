// One in-memory scope per account. The test harness issues device handles.
// No network listener, credentials, clipboard access or durable storage.
export const WINDOW = 30_000
export const DAY = 86_400_000

// Pure decision shared by both labs. Callers prepare the reply and publication
// before committing anything. A skipped sequence never consumes a newer head.
export function planExchange(state, { seq, op, skip, receive }, head) {
  if (!Number.isSafeInteger(seq) || seq <= 0 || seq < state.seq || seq > state.seq + 1)
    throw Error('out of sequence')
  if (seq === state.seq) {
    if (op !== state.op) throw Error('conflicting retry')
    return { retry: true }
  }
  const unread = !skip && receive && head && head.version > state.cursor
  return { retry: false, reply: unread ? head : null }
}

export class Relay {
  #now
  #retention
  #head = null
  #version = 0
  #devices = new Map()
  #history = new Map()

  constructor({ now = Date.now, days = 30 } = {}) {
    if (!Number.isInteger(days) || days < 1 || days > 30) throw Error('invalid retention')
    this.#now = now
    this.#retention = days * DAY
  }

  // In a persistent implementation, expire objects independently of requests too.
  sweep() {
    const time = this.#now()
    const stale = row => row && time - row.at >= WINDOW
    if (stale(this.#head)) this.#head = null
    for (const state of this.#devices.values()) {
      if (stale(state.reply)) state.reply = null
    }
    for (const [tag, row] of this.#history) {
      if (time - row.at >= this.#retention) this.#history.delete(tag)
      else break // ordered by last publication
    }
    return time
  }

  connect(id) {
    if (this.#devices.has(id)) throw Error('duplicate device')
    const state = { cursor: 0, seq: 0, reply: null }
    this.#devices.set(id, state)
    return {
      transact: ({ seq, op, packet, skip = false, receive = true }) => {
        // Single synchronous commit. Retries of the last request cannot republish.
        const at = this.sweep()
        const plan = planExchange(state, { seq, op, skip, receive }, this.#head)
        const result = () => ({
          op, published: state.published, row: structuredClone(state.reply),
          remaining: state.reply ? WINDOW - (at - state.reply.at) : 0
        })
        if (plan.retry) return result()
        if (packet && packet.source !== id) throw Error('wrong sender')
        const incoming = !skip && packet && structuredClone(packet)
        state.seq = seq
        state.op = op
        state.published = Boolean(incoming)
        if (skip) {
          state.reply = null
          return result()
        }
        if (incoming) {
          this.#head = { at, version: ++this.#version, packet: incoming }
          if (incoming.tag) {
            this.#history.delete(incoming.tag)
            this.#history.set(incoming.tag, this.#head)
          }
        }
        // Never hand the newly published B straight back to its sender.
        state.reply = plan.reply
        state.cursor = this.#version
        return result()
      },
      lookup: version => {
        this.sweep()
        for (const row of this.#history.values())
          if (row.version === version) return structuredClone(row)
      },
      history: (limit = 20) => {
        this.sweep()
        return structuredClone([...this.#history.values()].reverse().slice(0, limit))
      }
    }
  }
}
