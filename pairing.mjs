import { createHash, randomBytes, randomInt } from 'node:crypto'
import { closeSync, fsyncSync, openSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

// Reserved for offline samples. The resident service requires an explicit origin.
export const pilotOrigin = 'https://clipboard.invalid:8443'
export function serviceOrigin(value) {
  const match = typeof value === 'string' &&
    /^https:\/\/([a-zA-Z0-9.-]{1,253})(?::([1-9]\d{0,4}))?\/?$/.exec(value)
  if (!match) throw Error('invalid HTTPS origin')
  const host = match[1].toLowerCase()
  const labels = host.split('.')
  const port = Number(match[2] || 443)
  if (port > 65535 || labels.length < 2 || !/^[a-z]{2,63}$/.test(labels.at(-1))
    || labels.some(label => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label)))
    throw Error('invalid domain or port')
  const origin = 'https://' + host + (port === 443 ? '' : ':' + port)
  if (new URL(origin).origin !== origin) throw Error('ambiguous origin')
  return origin
}
export const digest = value => createHash('sha256').update(value).digest('hex')
const valid = value => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)

// One writer per pilot. A missing file always means unpaired.
export function phoneStore(directory, owner) {
  if (!valid(owner)) throw Error('invalid owner')
  const file = join(directory, 'phone.sha256')
  return {
    load() {
      let hash
      try { hash = readFileSync(file, 'ascii') }
      catch (e) { if (e.code === 'ENOENT') return null; throw e }
      if (hash === 'revoked') return null
      if (!/^[0-9a-f]{64}:[0-9a-f]{64}$/.test(hash)) throw Error('invalid device state')
      const [registeredBy, grantHash] = hash.split(':')
      return registeredBy === owner ? grantHash : null
    },
    save(hash) {
      if (hash !== null && !valid(hash)) throw Error('invalid device state')
      const temp = file + '.new'
      writeFileSync(temp, hash === null ? 'revoked' : owner + ':' + hash, { mode: 0o600, flush: true })
      renameSync(temp, file)
      if (process.platform !== 'win32') {
        const fd = openSync(directory, 'r')
        try { fsyncSync(fd) } finally { closeSync(fd) }
      }
    }
  }
}

export function pairing(owner, store, now, end) {
  let phone = store.load()
  if (!valid(owner) || (phone !== null && (!valid(phone) || phone === owner)))
    throw Error('invalid device state')
  let pending
  let inviteState = 'none'
  function replace(hash) {
    pending = undefined
    inviteState = 'cancelled'
    phone = null
    store.save(hash)
    phone = hash
  }
  return {
    status() {
      const inviting = !!pending && now() < pending.until
      return { paired: phone !== null, inviting,
        inviteState: pending && !inviting ? 'expired' : inviteState }
    },
    role(hash) {
      if (hash === owner) return 'windows'
      if (phone && phone === hash) return 'iphone'
    },
    invite() {
      const issued = now()
      const remainingMs = Math.min(90000, end - issued)
      if (remainingMs < 1000) return
      const ticket = randomBytes(24).toString('base64url')
      const pin = String(randomInt(1000000)).padStart(6, '0')
      pending = { hash: digest(ticket), pinHash: digest(pin), until: issued + remainingMs, tries: 5 }
      inviteState = 'pending'
      return { ticket, pin, remainingMs }
    },
    redeem(ticket, pin) {
      if (!pending || now() >= pending.until || digest(ticket) !== pending.hash) return
      if (digest(pin) !== pending.pinHash) {
        if (--pending.tries === 0) {
          pending = undefined
          inviteState = 'cancelled'
        }
        return
      }
      const grant = randomBytes(32).toString('hex')
      replace(digest(grant))
      inviteState = 'completed'
      return grant
    },
    revoke() {
      replace(null)
    }
  }
}

const page = readFileSync(new URL('./pair.html', import.meta.url), 'utf8')
export function showPair(res) {
  const nonce = randomBytes(16).toString('base64')
  res.writeHead(200, {
    'Content-Type': 'text/html; charset=utf-8',
    'Referrer-Policy': 'same-origin',
    'Content-Security-Policy': `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'nonce-${nonce}'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'`,
    'X-Frame-Options': 'DENY'
  })
  res.end(page.replaceAll('NONCE', nonce))
}
