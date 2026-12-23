import { pair } from '../../shortcuts/offline-probe/spake.js'
import { bytesToHex, hexToBytes } from '../../shortcuts/offline-probe/node_modules/@noble/curves/utils.js'

// The result of this function is read by Android through evaluateJavascript.
// Neither input nor output enters the DOM, URL, console, or a JS-to-Java object.
globalThis.cbmRespond = (offer, code) => {
  try {
    const match = /^CBP1\.([a-f0-9]{32})\.offer\.(04[a-f0-9]{128})$/.exec(offer)
    if (offer.length !== 174 || !match || code.length !== 6 || !/^[0-9]{6}$/.test(code)) return null
    const {sent, confirm, key, expected} = pair(match[1], code, hexToBytes(match[2]))
    try {
      return 'CBP1.' + match[1] + '.proof.' + bytesToHex(sent) + bytesToHex(confirm) +
        '.' + bytesToHex(key) + '.' + bytesToHex(expected)
    } finally {
      key.fill(0)
      expected.fill(0)
    }
  } catch {
    return null
  }
}
