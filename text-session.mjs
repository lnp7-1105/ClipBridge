// Only the two paired devices in one temporary pilot. No clipboard history API.
import { createHmac, randomBytes, randomUUID } from 'node:crypto'
import { CloudLab } from './cloud.mjs'
import { post } from './cloud-client.mjs'
import { residentSession } from './resident.mjs'

export function shortText(value) {
  return typeof value === 'string' && value.length > 0 && value.length <= 2000 &&
    value.isWellFormed() && !value.includes('\0') && [...value].length <= 1000
}

function device(send, grant, now, resident) {
  const key = randomBytes(32)
  const mark = text => createHmac('sha256', key).update(text).digest('hex')
  const exchange = body => post(send, '/v1/exchange', body, grant.token)
  let sequence = 0, pending, permit, permitUntil
  function sweep() {
    if (!resident) return
    const at = now()
    if (at >= permitUntil) permit = undefined
    if (pending && at >= pending.until) pending = undefined
  }
  // A pull can succeed locally and lose its acknowledgement. Keep only keyed
  // equality markers for possible clipboard states until a write or input is
  // confirmed. Empty pulls cannot tell us which value the device still has.
  const possible = new Set()
  function confirm(value) {
    possible.clear()
    possible.add(value)
  }

  function run(text, session) {
    const input = text === undefined ? undefined : mark(text)
    const publish = input !== undefined && !possible.has(input)
    // A swap presenting the delivered value is an implicit acknowledgement.
    const applied = pending && input === pending.output
    if (pending && !applied && !publish) {
      const saved = exchange({ seq: sequence, op: pending.op, mode: 'skip' })
      if (saved.row) {
        if (input !== undefined) confirm(input)
        possible.add(pending.output)
        pending.receipt = session
        return { text: saved.row.text, published: false }
      }
    }
    // Never evict an uncertain marker and accidentally republish old text.
    // A confirmed write or a swap with the actual clipboard resolves ambiguity.
    if (resident && input === undefined && possible.size >= 64) return
    const op = randomUUID()
    const command = { seq: sequence + 1, op }
    const at = now()
    const result = exchange(publish
      ? { ...command, mode: 'manual', kind: 'sensitive', text }
      : { ...command, mode: 'pull' })
    sequence = command.seq
    if (input !== undefined) confirm(input)
    pending = result.row ? { output: mark(result.row.text), op, receipt: session,
      until: at + result.remainingMs } : undefined
    if (pending) possible.add(pending.output)
    return { text: result.row?.text ?? '', published: result.published }
  }

  function handle(path, body) {
    sweep()
    const size = Object.keys(body).length
    if (path === '/pilot/v2/ready' && !size) {
      // One outstanding preflight per authenticated device. Superseded and
      // duplicate POSTs must not overwrite a newer operation.
      permit = randomBytes(16).toString('hex')
      permitUntil = now() + 300000
      return { session: permit }
    }
    if (typeof body.session !== 'string') return
    if (path === '/pilot/v2/ack' && size === 1 && pending?.receipt === body.session) {
      confirm(pending.output)
      pending = undefined
      return { accepted: true }
    }
    if (body.session !== permit) return
    const pull = path === '/pilot/v2/pull' && size === 1
    if (!pull && !(path === '/pilot/v2/swap' && size === 2 && shortText(body.text))) return
    permit = undefined
    return run(pull ? undefined : body.text, body.session)
  }
  return { handle, sweep }
}

export function temporarySession(now, { resident = false } = {}) {
  if (resident) return residentSession(now, value =>
    typeof value === 'string' && value.length > 0 && value.isWellFormed() && !value.includes('\0'))
  const cloud = new CloudLab({ now, temporaryOnly: true })
  const send = request => cloud.request(request)
  const owner = post(send, '/v1/register', { platform: 'Windows' })
  const { invite } = post(send, '/v1/invite', {}, owner.token)
  const phone = post(send, '/v1/join', { platform: 'iPhone' }, invite)
  const devices = { windows: device(send, owner, now, resident), iphone: device(send, phone, now, resident) }
  return {
    sweep() { cloud.sweep(); devices.windows.sweep(); devices.iphone.sweep() },
    handle(role, path, body) {
      if (!Object.hasOwn(devices, role) || !body || typeof body !== 'object' || Array.isArray(body)) return
      return devices[role].handle(path, body)
    }
  }
}
