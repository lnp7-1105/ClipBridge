import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'

const endpoint = 'https://routinehub.co/api/v1/sign-shortcut'
const names = ['剪桥临传1.0', '剪桥历史1.0']
class SigningError extends Error {}

export async function sign(name, template, key, send = fetch) {
  if (!key?.trim()) throw new SigningError('请在 hubsign 环境配置 HUBSIGN_API_KEY')
  if (!names.includes(name) || !template.subarray(0, 8).equals(Buffer.from('bplist00')))
    throw new SigningError('需要未签名的剪桥模板')
  const form = new FormData()
  form.set('shortcut_name', name)
  form.set('shortcut_file', new Blob([template]), name + '.shortcut')
  form.set('api_key', key)
  const response = await send(endpoint, {
    method: 'POST', body: form, redirect: 'error', signal: AbortSignal.timeout(60000)
  })
  if (response.status === 402) throw new SigningError('请检查 RoutineHub 会员是否有效且包含 HubSign')
  if (response.status !== 200) throw new SigningError('HubSign HTTP ' + response.status)
  const data = Buffer.from(await response.arrayBuffer())
  // This is only a container check. Import and verify on a test iPhone before release.
  if (data.length < 64 || !data.subarray(0, 4).equals(Buffer.from('AEA1')))
    throw new SigningError('未收到预期的快捷指令文件')
  return data
}

async function main() {
  const output = new URL('../dist/hubsign/', import.meta.url)
  await mkdir(new URL('../dist/', import.meta.url), { recursive: true })
  await mkdir(output)
  for (const name of names) {
    const template = await readFile(new URL('./dist/' + name + '-unsigned.shortcut', import.meta.url))
    const result = await sign(name, template, process.env.HUBSIGN_API_KEY)
    await writeFile(new URL(name + '.shortcut', output), result, { flag: 'wx' })
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  main().catch(error => {
    // Never print HTTP bodies, request data or low-level error details.
    console.error(error instanceof SigningError
      ? error.message : 'HubSign 签名失败，请检查网络、模板和输出目录。')
    process.exitCode = 1
  })
}
