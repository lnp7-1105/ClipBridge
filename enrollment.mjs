// Only the local service account can issue an initial setup link or approve
// an explicit change of owner. The public listener can redeem a link once.
import { createServer, request } from 'node:http'
import { closeSync, fsyncSync, mkdirSync, lstatSync, openSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { randomBytes, randomUUID, timingSafeEqual } from 'node:crypto'
import { createInterface } from 'node:readline/promises'
import { setTimeout as sleep } from 'node:timers/promises'
import { pathToFileURL } from 'node:url'
import { digest, phoneStore } from './pairing.mjs'

export function connectionLinks(now) {
  let current
  return {
    issue(origin) {
      const secret = randomBytes(32).toString('base64url')
      current = { proof: Buffer.from(digest(secret), 'hex'), until: now() + 15 * 60_000 }
      return origin + '/#cb-connect=' + secret
    },
    consume(secret) {
      if (!current || now() >= current.until || typeof secret !== 'string' ||
          !/^[a-zA-Z0-9_-]{43}$/.test(secret) ||
          !timingSafeEqual(current.proof, Buffer.from(digest(secret), 'hex'))) return false
      current = undefined
      return true
    },
    clear() { current = undefined }
  }
}

export function pendingComputers(now) {
  const pending = new Map()
  function expire() {
    for (const [hash, entry] of pending) if (entry.until <= now()) pending.delete(hash)
  }
  return {
    offer(hash) {
      expire()
      if (!/^[a-f0-9]{64}$/.test(hash) || (!pending.has(hash) && pending.size >= 32)) return false
      const reference = pending.get(hash)?.reference || randomUUID()
      pending.set(hash, { reference, until: now() + 90_000 })
      return true
    },
    list() {
      expire()
      return Array.from(pending, ([hash, entry]) => ({ id: hash.slice(0, 12), reference: entry.reference }))
    },
    match(id, reference) {
      expire()
      const matches = Array.from(pending.keys()).filter(hash => hash.slice(0, 12) === id)
      return matches.length === 1 && pending.get(matches[0]).reference === reference ? matches[0] : null
    },
    clear() { pending.clear() }
  }
}

export function savedOwner(directory, legacy, origin) {
  let id
  let migrating = false
  try { id = readFileSync(join(directory, 'windows.id'), 'utf8') }
  catch (err) {
    if (err.code !== 'ENOENT') throw err
    try { id = readFileSync(legacy, 'utf8') }
    catch (e) { if (e.code === 'ENOENT') return null; throw e }
    if (id === '') return null
    migrating = true
  }
  if (!/^cbw1-[a-f0-9]{64}$/.test(id)) throw Error('invalid registration')
  const hash = id.slice(5)
  // An old bind mount alone cannot prove this is the original volume.
  // Only migrate when the legacy PC still owns a live grant on this origin.
  if (migrating && !phoneStore(directory, digest(origin + '\n' + hash)).load()) return null
  return hash
}

function socketPath(directory) {
  const path = join(directory, 'admin', 'approval.sock')
  if (Buffer.byteLength(path) > 100) throw Error('admin socket path too long')
  return path
}

export function adminSocket(directory, owner, pending, activate, origin, now) {
  const path = socketPath(directory)
  const dir = join(directory, 'admin')
  mkdirSync(dir, { recursive: true, mode: 0o700 })
  const info = lstatSync(dir)
  if (!info.isDirectory() || info.uid !== process.getuid() || (info.mode & 0o077)) throw Error('unsafe admin directory')
  // Only start once the public listener has acquired this instance's port.
  const old = lstatSync(path, { throwIfNoEntry: false })
  if (old?.isSocket()) unlinkSync(path)
  else if (old) throw Error('invalid admin socket path')
  const links = connectionLinks(now)
  function commitOwner(hash) {
    if (!hash || hash === owner) return false
    try {
      const file = join(directory, 'windows.id')
      writeFileSync(file + '.new', 'cbw1-' + hash, { mode: 0o600, flush: true })
      activate(hash, () => renameSync(file + '.new', file))
      owner = hash
      pending.clear()
      links.clear()
      // The running service has already switched owners if this sync fails.
      const fd = openSync(directory, 'r')
      try { fsyncSync(fd) } finally { closeSync(fd) }
      return true
    } catch { return 'storage-error' }
  }
  const server = createServer((req, res) => {
    const send = data => res.end(JSON.stringify(data))
    if (req.method === 'POST' && req.url === '/issue')
      return send(owner === null ? links.issue(origin) : null)
    if (req.method === 'GET' && req.url === '/pending')
      return send({ candidates: pending.list(), replacing: owner !== null })
    const match = /^\/approve\/([a-f0-9-]{36})\/([a-f0-9]{12})$/.exec(req.url)
    if (req.method !== 'POST' || !match) return send(false)
    send(commitOwner(pending.match(match[2], match[1])))
  })
  server.on('error', () => { console.error('本机登记服务无法启动。'); process.exit(1) })
  server.listen(path)
  return {
    close() { server.close() },
    redeem(hash, secret) {
      // There is no await between checking the owner, consuming and committing.
      if (owner !== null || !links.consume(secret)) return false
      return commitOwner(hash)
    }
  }
}

function call(directory, path, method = 'GET') {
  return new Promise((resolve, reject) => {
    const req = request({ socketPath: socketPath(directory), path, method, agent: false }, res => {
      let data = ''
      res.setEncoding('utf8').on('data', s => { data += s }).on('end', () => {
        try { resolve(JSON.parse(data)) } catch { reject(Error()) }
      }).on('error', reject)
    })
    req.on('error', reject).setTimeout(3000, () => req.destroy(Error())).end()
  })
}

async function confirm() {
  const directory = process.env.STATE_DIRECTORY || join(process.cwd(), 'pilot-private', 'state')
  const issue = process.argv[2] === 'issue'
  if (issue && process.stdout.isTTY) throw Error()
  if (!issue) console.log('正在等待电脑申请，请打开剪桥配对页。')
  for (let attempt = 0; attempt < 120; attempt++) {
    let result
    try {
      if (issue) {
        const link = await call(directory, '/issue', 'POST')
        if (link) process.stdout.write(link)
        return
      }
      result = await call(directory, '/pending')
    }
    catch (error) {
      if (attempt >= 10 || !['ENOENT', 'ECONNREFUSED'].includes(error.code)) throw error
    }
    if (!result?.candidates.length) { await sleep(1000); continue }
    const { candidates, replacing } = result
    console.log('待登记电脑')
    for (const { id } of candidates) console.log('  ' + id.match(/.{4}/g).join('  '))
    if (replacing) console.log('确认后将替换原电脑，旧手机和待用二维码都会失效。')
    const input = createInterface({ input: process.stdin, output: process.stdout })
    try {
      const answer = (await input.question(candidates.length === 1
        ? '请核对电脑屏幕上的编号。一致请按 y 回车，其他输入取消。\n'
        : '请输入要登记的完整电脑编号，直接回车取消。\n')).trim().toLowerCase()
      const selected = candidates.length === 1
        ? (answer === 'y' ? candidates : [])
        : candidates.filter(entry => entry.id === answer.replaceAll(' ', ''))
      if (selected.length !== 1) { console.log('已取消登记。'); return }
      const { id, reference } = selected[0]
      const result = await call(directory, '/approve/' + reference + '/' + id, 'POST')
      if (result === 'storage-error') {
        console.error('登记写入未确认。请检查持久卷并核对设备状态，旧手机可能需要重新配对。')
        process.exitCode = 1
        return
      }
      if (result !== true) throw Error()
      console.log('登记完成。请用手机扫描电脑上的二维码。')
      return
    } finally { input.close() }
  }
  console.log('未收到申请，请检查电脑与服务器的连接。')
  process.exitCode = 1
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  confirm().catch(() => {
    console.error(process.argv[2] === 'issue'
      ? '生成专属地址失败。请检查服务状态和持久目录，使用部署脚本重试。'
      : '登记未确认。请检查服务状态、申请有效期和编号是否唯一，再重试。')
    process.exitCode = 1
  })
}
