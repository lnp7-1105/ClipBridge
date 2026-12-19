// Offline model of envelope encryption. No key files and no network KMS calls.
import {
  createCipheriv, createDecipheriv, createHmac, generateKeySync, hkdfSync, randomBytes
} from 'node:crypto'

function seal(key, context, bytes) {
  const iv = randomBytes(12)
  const cipher = createCipheriv('aes-256-gcm', key, iv)
  cipher.setAAD(Buffer.from(JSON.stringify(context)))
  return Buffer.concat([iv, cipher.update(bytes), cipher.final(), cipher.getAuthTag()])
    .toString('base64')
}

function open(key, context, value) {
  const bytes = Buffer.from(value, 'base64')
  if (bytes.length <= 28 || bytes.toString('base64') !== value) throw Error('bad envelope')
  const decipher = createDecipheriv('aes-256-gcm', key, bytes.subarray(0, 12), { authTagLength: 16 })
  decipher.setAAD(Buffer.from(JSON.stringify(context)))
  decipher.setAuthTag(bytes.subarray(-16))
  return Buffer.concat([decipher.update(bytes.subarray(12, -16)), decipher.final()])
}

export class MemoryKms {
  #master = generateKeySync('aes', { length: 256 })

  issue(groupId) {
    const root = randomBytes(32)
    try {
      return seal(this.#master, ['group/v1', groupId], root)
    } finally {
      root.fill(0)
    }
  }

  // The running service can unwrap group keys. A database snapshot alone cannot.
  unlock({ id, wrapped }) {
    const root = open(this.#master, ['group/v1', id], wrapped)
    const derive = name => hkdfSync('sha256', root, id, 'clip-cloud/v1/' + name, 32)
    try {
      const encryption = derive('content')
      const dedup = derive('dedup')
      const context = row => [
        'clip/v1', id, row.version, row.at, row.source, row.platform, row.tag
      ]
      return {
        encrypt(meta, text, keep) {
          const tag = keep ? createHmac('sha256', dedup).update(text).digest('hex') : null
          const row = { ...meta, tag }
          return { ...row, box: seal(encryption, context(row), Buffer.from(text)) }
        },
        decrypt(row) {
          return open(encryption, context(row), row.box).toString('utf8')
        }
      }
    } finally {
      root.fill(0)
    }
  }
}
