// Resident-only two-device mailbox. Each direction has one current value and
// at most one unacknowledged delivery. All retained bodies use the existing KMS.
import { createHmac, randomBytes, randomUUID } from 'node:crypto'
import { MemoryKms } from './cloud-keys.mjs'
import { shortcutList } from './history.mjs'

const ttl = 300_000
const historyTtl = 30 * 24 * 60 * 60 * 1000
const historyLimit = 20
const ticket = () => randomBytes(16).toString('hex')
const exact = (body, ...fields) => Object.keys(body).length === fields.length &&
  fields.every(key => Object.hasOwn(body, key))

export function residentSession(now, shortText) {
  const epoch = randomUUID()
  const kms = new MemoryKms()
  const keys = kms.unlock({ id: epoch, wrapped: kms.issue(epoch) })
  let version = 0, order = 0, waiter, history = []
  function endpoint() {
    const key = randomBytes(32)
    return { possible: new Set(), mark: s => createHmac('sha256', key).update(s).digest('hex') }
  }
  const windows = endpoint(), iphone = endpoint()
  const alive = row => row && now() >= row.at && now() - row.at < ttl
  function sweep() {
    for (const d of [windows, iphone]) {
      for (const field of ['permit', 'head', 'pending', 'lastAck', 'lastSend']) {
        if (!alive(d[field])) d[field] = undefined
      }
    }
    const cutoff = now() - historyTtl
    history = history.filter(row => row.at > cutoff)
  }

  function publish(dst, text, conflict) {
    const row = keys.encrypt({ at: now(), version: ++version, order: ++order, source: epoch,
      platform: dst === windows ? 'iPhone' : 'Windows' }, text, false)
    dst.head = { ...row, conflict }
    // Keep previews encrypted and avoid opening 20 full bodies for a list.
    const preview = text.length <= 512 ? row : keys.encrypt({
      at: row.at, version: row.version, source: epoch + '/preview', platform: row.platform
    }, text.slice(0, 512).toWellFormed() + '…', false)
    history = [{ ...row, preview }, ...history].slice(0, historyLimit)
    return row.version
  }

  function listHistory() {
    sweep()
    const rows = history.map(row => ({
      source: row.platform,
      text: keys.decrypt(row.preview),
      version: row.version
    }))
    const { labels, values } = shortcutList(rows, row => row.version)
    return { labels, versions: values }
  }

  function recallHistory(device, body) {
    // A Shortcuts text interpolation may encode a numeric field as a string.
    const requested = typeof body.version === 'string' && /^[1-9][0-9]{0,15}$/.test(body.version)
      ? Number(body.version) : body.version
    if (!Number.isSafeInteger(requested) || requested <= 0) return
    const row = history.find(item => item.version === requested)
    if (!row) return
    const text = keys.decrypt(row)
    // A recalled clipboard value must not become a new publication on the
    // next Shortcut run.
    confirm(device, device.mark(text))
    return { version: row.version, text }
  }

  function confirm(d, mark) {
    d.possible.clear()
    d.possible.add(mark)
  }
  function applied(d) {
    confirm(d, d.pending.output)
    // Do not keep ciphertext after acknowledgment.
    d.lastAck = { at: d.pending.at, version: d.pending.version, receipt: d.pending.receipt }
    d.pending = undefined
  }
  function offer(d, receipt) {
    if (!d.pending && d.head) {
      const output = d.mark(keys.decrypt(d.head))
      d.pending = { ...d.head, output }
      d.head = undefined
    }
    if (!d.pending) return ''
    d.possible.add(d.pending.output)
    d.pending.receipt = receipt
    return keys.decrypt(d.pending)
  }

  function ready(d) {
    d.permit = { at: now(), session: ticket(), order }
    return { session: d.permit.session }
  }
  function v2(d, path, body) {
    if (path === '/pilot/v2/ready' && exact(body)) return ready(d)
    if (typeof body.session !== 'string') return
    if (path === '/pilot/v2/ack' && exact(body, 'session') && d.pending?.receipt === body.session) {
      applied(d)
      return { accepted: true }
    }
    if (body.session !== d.permit?.session) return
    const pull = path === '/pilot/v2/pull' && exact(body, 'session')
    if (!pull && !(path === '/pilot/v2/swap' && exact(body, 'text', 'session') && shortText(body.text))) return
    const phoneStartedOrder = d.permit.order
    d.permit = undefined
    const input = pull ? undefined : d.mark(body.text)
    const published = !pull && !d.possible.has(input)
    if (pull && !d.pending && d.possible.size >= 64) return
    if (!pull) {
      if (d.pending?.output === input) applied(d)
      confirm(d, input)
    }
    const text = offer(d, body.session)
    if (published) {
      // Protect Windows text published after the phone shortcut began. Earlier
      // Windows text predates this explicit phone action, so the phone value
      // can be received automatically.
      const newestDesktopOrder = Math.max(
        windows.pending?.order ?? 0, windows.head?.order ?? 0, windows.lastSend?.order ?? 0
      )
      publish(d === iphone ? windows : iphone, body.text,
        d === iphone && newestDesktopOrder > phoneStartedOrder)
    }
    return { text, published }
  }

  // Long polls never issue permits or deliver text. Only one waiter per pair.
  function state() {
    sweep()
    const row = windows.pending ?? windows.head
    return { epoch, id: row?.version ?? 0, conflict: !!row?.conflict }
  }
  function changed(body) {
    const current = state()
    return body.epoch !== epoch || current.id !== body.id || current.conflict !== body.conflict
  }
  function wake(force = false) {
    if (waiter && (force || changed(waiter.body))) waiter.finish()
  }
  function wait(body, res, reply) {
    if (!body || typeof body !== 'object' || Array.isArray(body) ||
        !exact(body, 'epoch', 'id', 'conflict') || typeof body.epoch !== 'string' ||
        !Number.isSafeInteger(body.id) || body.id < 0 || typeof body.conflict !== 'boolean') return reply(400)
    if (changed(body)) return reply(200, state())
    if (waiter) return reply(409)
    res.setTimeout(25_000)
    const timer = setTimeout(finish, 20_000)
    function finish() {
      clearTimeout(timer)
      res.off('close', finish)
      waiter = undefined
      if (!res.destroyed) reply(200, state())
    }
    waiter = { body, finish }
    res.once('close', finish)
  }

  function desktop(path, body) {
    if (path === '/pilot/v3/state' && exact(body)) return state()
    // Include messages hidden behind an unacknowledged delivery. This is an
    // ordering boundary, never a cursor for receiving or acknowledging text.
    if (path === '/pilot/v3/boundary' && exact(body)) return { ...state(), id: version }
    if (body.epoch !== epoch) return
    if (path === '/pilot/v3/ready' && exact(body, 'epoch')) return ready(windows)
    if (path === '/pilot/v3/send' && exact(body, 'epoch', 'session', 'text') &&
        typeof body.session === 'string' && shortText(body.text)) {
      const input = windows.mark(body.text)
      const last = windows.lastSend
      if (last?.session === body.session) {
        if (input === last.input) return { published: last.published }
        return
      }
      if (windows.permit?.session !== body.session) return
      windows.permit = undefined
      const published = !windows.possible.has(input)
      let sentVersion = windows.lastSend?.version ?? 0
      if (published) {
        sentVersion = publish(iphone, body.text, false)
        confirm(windows, input)
      } else {
        order++
      }
      // Neither the unread value nor a previous delivery is consumed.
      for (const row of [windows.pending, windows.head]) {
        if (row) row.conflict = true
      }
      windows.lastSend = { session: body.session, input, published, order, version: sentVersion, at: now() }
      return { published }
    }
    if (!exact(body, 'epoch', 'id') || !Number.isSafeInteger(body.id) || body.id <= 0) return
    if (path === '/pilot/v3/skip') {
      // An interrupted Windows write must not pin later phone messages.
      // Never touch a newer delivery, its history, or the ACK for a real write.
      if (windows.pending?.version === body.id) {
        windows.possible.delete(windows.pending.output)
        windows.pending = undefined
      }
      return { accepted: true }
    }
    const automatic = path === '/pilot/v3/auto-receive'
    if (automatic && state().conflict) return
    if ((automatic || path === '/pilot/v3/receive') && state().id === body.id && (windows.pending || windows.possible.size < 64)) {
      const text = offer(windows)
      const remainingMs = windows.pending.at + ttl - now()
      if (remainingMs > 0) return { id: body.id, text, remainingMs }
    }
    if (path === '/pilot/v3/ack') {
      if (windows.pending?.version === body.id) applied(windows)
      if (windows.lastAck?.version === body.id) return { accepted: true }
    }
  }
  return {
    wait, close: () => wake(true),
    sweep() { sweep(); wake() },
    handle(role, path, body) {
      if (!body || typeof body !== 'object' || Array.isArray(body)) return
      sweep()
      const device = role === 'windows' ? windows : role === 'iphone' ? iphone : null
      if (!device) return
      const result = path === '/pilot/v3/history' && exact(body)
        ? listHistory()
        : path === '/pilot/v3/recall' && Object.keys(body).length === 1
          ? recallHistory(device, body)
          : path.startsWith('/pilot/v3/')
            ? device === windows ? desktop(path, body) : undefined
            : v2(device, path, body)
      wake()
      return result
    }
  }
}
