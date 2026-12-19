// JSON representation of an encrypted lab packet. The relay never needs a key.
const fields = ['v', 'source', 'tag', 'nonce', 'data', 'auth']

function invalid() {
  throw Error('invalid encrypted packet')
}

function checkMetadata({ source, tag }) {
  if (typeof source !== 'string' || !source || !source.isWellFormed()) invalid()
  if (tag !== null && (typeof tag !== 'string' || !/^[0-9a-f]{64}$/.test(tag))) invalid()
}

function asBytes(value, size) {
  if (!(value instanceof Uint8Array) || !value.length || (size && value.length !== size)) invalid()
  return Buffer.from(value)
}

function unpack(value, size) {
  if (typeof value !== 'string') invalid()
  const bytes = asBytes(Buffer.from(value, 'base64'), size)
  if (bytes.toString('base64') !== value) invalid()
  return bytes
}

export function encodePacket({ source, tag, nonce, data, auth }) {
  checkMetadata({ source, tag })
  return {
    v: 1, source, tag,
    nonce: asBytes(nonce, 12).toString('base64'),
    data: asBytes(data).toString('base64'),
    auth: asBytes(auth, 16).toString('base64')
  }
}

export function decodePacket(packet) {
  if (!packet || packet.v !== 1 || Object.keys(packet).length !== fields.length ||
      !fields.every(field => Object.hasOwn(packet, field))) invalid()
  checkMetadata(packet)
  const { source, tag, nonce, data, auth } = packet
  return { source, tag, nonce: unpack(nonce, 12), data: unpack(data), auth: unpack(auth, 16) }
}
