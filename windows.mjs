import { spawnSync } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { join } from 'node:path'
import { access, prepareWindows, samples } from './pilot.mjs'
import { pilotOrigin } from './pairing.mjs'
import qrcode from './vendor/qrcode.mjs'

export function pairMatrix(origin, ticket) {
  if (origin !== pilotOrigin || typeof ticket !== 'string' || !/^[\w-]{32}$/.test(ticket)) throw Error()
  const qr = qrcode(0, 'M')
  qr.addData(origin + '/pilot/pair#' + ticket)
  qr.make()
  const size = qr.getModuleCount()
  return Array.from({ length: size }, (_, y) =>
    Array.from({ length: size }, (_, x) => qr.isDark(y, x) ? '1' : '0').join(''))
}

function showPairing(view) {
  const shell = join(process.env.SystemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe')
  const file = fileURLToPath(new URL('./windows-pair.ps1', import.meta.url))
  const result = spawnSync(shell, ['-NoProfile', '-NonInteractive', '-STA', '-File', file],
    { input: JSON.stringify(view) + '\n', stdio: ['pipe', 'ignore', 'ignore'],
      windowsHide: true, timeout: 95000 })
  if (result.status !== 0) throw Error('pairing window unavailable')
}

function clipboard(command) {
  const shell = join(process.env.SystemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe')
  const file = fileURLToPath(new URL('./windows-clipboard.ps1', import.meta.url))
  const result = spawnSync(shell, ['-NoProfile', '-NonInteractive', '-STA', '-File', file],
    { input: command + '\n', encoding: 'utf8', windowsHide: true, timeout: 5000, maxBuffer: 256 })
  if (result.status !== 0) throw Error('clipboard unavailable')
  return result.stdout
}

export async function windowsAction(origin, credential, action, board = clipboard, now = () => performance.now(), send = fetch, display = showPairing) {
  const url = new URL(origin)
  if (url.protocol !== 'https:' || url.username || url.password || url.href !== url.origin + '/')
    throw Error('invalid origin')
  // The default HTTPS port on this host belongs to a different service.
  if (url.hostname.replace(/\.+$/, '') === 'cb.381617.xyz' && url.port !== '8443')
    throw Error('invalid pilot port')
  if (action === 'pair' || action === 'revoke') {
    if (url.origin !== pilotOrigin) throw Error('invalid pairing origin')
    const started = Date.now()
    const reply = await send(pilotOrigin + '/pilot/pair/' + (action === 'pair' ? 'invite' : 'revoke'), {
      method: 'POST', redirect: 'error', signal: AbortSignal.timeout(5000),
      headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + credential }, body: '{}'
    })
    if (!reply.ok) throw Error('pairing refused')
    const data = await reply.json()
    if (action === 'revoke') {
      if (data.revoked !== true) throw Error()
      return '已撤销手机授权和待用二维码。'
    }
    if (!Number.isInteger(data.remainingMs) || data.remainingMs < 1 || data.remainingMs > 90000 ||
        typeof data.pin !== 'string' || !/^\d{6}$/.test(data.pin)) throw Error()
    display({ rows: pairMatrix(url.origin, data.ticket), pin: data.pin, deadline: started + data.remainingMs })
    return '配对窗口已关闭。请用手机的历史入口验证授权。'
  }
  const recall = /^[1-9]\d{0,12}$/.test(action)
  if (!recall && !['swap', 'pull', 'history'].includes(action)) throw Error('invalid action')
  const before = action === 'history' ? null : board('read')
  if (before !== null && !samples.includes(before)) throw Error('not a sample')
  const body = recall ? { version: Number(action) } : action === 'swap' ? { sample: before } : {}
  const wallStart = Date.now()
  const started = now()
  const res = await send(url.origin + '/pilot/' + (recall ? 'recall' : action), {
    method: 'POST', redirect: 'error', signal: AbortSignal.timeout(5000),
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + credential },
    body: JSON.stringify(body)
  })
  if (!res.ok) throw Error('pilot refused')
  const data = await res.json()
  if (action === 'history') {
    return data.labels.map(label => {
      const version = data.versions[label]
      if (!/^\d\d · (Windows|iPhone) · CB-[ABC]$/.test(label) || !Number.isSafeInteger(version))
        throw Error('unexpected history')
      return version + '  ' + label
    }).join('\n') || '暂无历史'
  }
  if (data.sample === '') return '已完成，没有新内容需要写入。'
  if (!samples.includes(data.sample)) throw Error('unexpected sample')
  if (!recall && !(Number.isInteger(data.remainingMs) && data.remainingMs > now() - started && data.remainingMs <= 30000))
    return '回复过期，已保留剪贴板。'
  const deadline = recall ? 0 : wallStart + data.remainingMs
  board(before + ' ' + data.sample + ' ' + deadline)
  return '已写入联调样例。'
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    if (process.platform !== 'win32') throw Error()
    if (process.argv[2] === 'init' && process.argv.length === 3) {
      prepareWindows()
      console.log('仅将 pilot-private 下的 windows.id 登记给管理员，保留 windows.access 在本机。')
    } else {
      const [origin, action] = process.argv.length === 3 ? [pilotOrigin, process.argv[2]] : process.argv.slice(2)
      if (origin !== pilotOrigin) throw Error()
      console.log(await windowsAction(origin, access('windows'), action))
    }
  } catch {
    console.error('联调未完成。请检查样例、授权、证书或连接。结果不确定时请勿重复发送。')
    process.exitCode = 1
  }
}
