// RFC 9382, directed P-256/SHA-256/HKDF/HMAC suite, party B.
// The page runs synchronously. No private scalar survives this operation.
import { p256 } from '@noble/curves/nist.js'
import { bytesToNumberBE, numberToBytesBE, concatBytes } from '@noble/curves/utils.js'
import { sha256, sha512 } from '@noble/hashes/sha2.js'
import { hkdf } from '@noble/hashes/hkdf.js'
import { hmac } from '@noble/hashes/hmac.js'

const P = p256.Point
const M = P.fromHex('02886e2f97ace46e55ba9dd7242579f2993b64e16ef3dcab95afd497333d8fa12f')
const N = P.fromHex('03d8bbd6c639c62937b04d997f38c3770719c629d7014d49a24b4f98baa1292b49')
const bytes = s => new TextEncoder().encode(s)

function lv(data) {
  const length = new Uint8Array(8)
  new DataView(length.buffer).setUint32(0, data.length, true)
  return concatBytes(length, data)
}

export function respond(a, b, aad, share, w, y) {
  if (share.length !== 65 || share[0] !== 4) throw Error()
  const pa = P.fromBytes(share)
  pa.assertValidity()
  const base = pa.subtract(M.multiply(w))
  if (base.is0()) throw Error()
  const pb = P.BASE.multiply(y).add(N.multiply(w))
  if (pb.is0()) throw Error()
  const sent = pb.toBytes(false)
  const point = base.multiply(y).toBytes(false)
  const tt = concatBytes(...[a,b,share,sent,point,numberToBytesBE(w,32)].map(lv))
  const hash = sha256(tt)
  const kc = hkdf(sha256,hash.slice(16),undefined,concatBytes(bytes('ConfirmationKeys'),aad),32)
  return {sent, key:hash.slice(0,16), confirm:hmac(sha256,kc.slice(16),tt),
    expected:hmac(sha256,kc.slice(0,16),tt)}
}

export function pair(id, code, share) {
  const w = bytesToNumberBE(sha512(bytes('CBP1/password/' + id + '/' + code))) % P.Fn.ORDER
  return respond(bytes('CBP1/windows/' + id),bytes('CBP1/iphone'),bytes('CBP1/invitation'),
    share,w,bytesToNumberBE(p256.utils.randomSecretKey()))
}
