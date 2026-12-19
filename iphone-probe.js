// 仅用于“在网页上运行 JavaScript”。不读取网页、剪贴板或账号。
;(async () => {
  if (globalThis.isSecureContext !== true) return '剪桥自检：未确认安全上下文，未测试'

  async function prfStatus() {
    const client = globalThis.PublicKeyCredential
    if (typeof client?.getClientCapabilities !== 'function') return '无查询接口'
    const caps = await client.getClientCapabilities()
    const value = caps['extension:prf']
    if (value === true) return '声明支持'
    if (value === false) return '声明不支持'
    return '未声明'
  }

  async function checkCrypto() {
    const api = globalThis.crypto
    if (!api?.subtle || !api.getRandomValues) return '缺少 Web Crypto'
    const { subtle } = api
    const utf8 = new TextEncoder()
    const bytes = text => utf8.encode(text)
    const seed = api.getRandomValues(new Uint8Array(32))
    const base = await subtle.importKey('raw', seed, 'HKDF', false, ['deriveKey'])
    seed.fill(0)
    const derive = (purpose, type, uses) => subtle.deriveKey({
      name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(), info: bytes('clip-lab/' + purpose)
    }, base, type, false, uses)
    const aes = await derive('encryption', { name: 'AES-GCM', length: 256 }, ['encrypt', 'decrypt'])
    const mac = await derive('dedup', { name: 'HMAC', hash: 'SHA-256', length: 256 }, ['sign'])
    const plain = bytes('剪桥自检 👩🏽‍💻\r\n  item.text')
    const digest = new Uint8Array(await subtle.sign('HMAC', mac, plain))
    if (digest.length !== 32) return '摘要长度异常'
    const tag = Array.from(digest, n => n.toString(16).padStart(2, '0')).join('')
    const iv = api.getRandomValues(new Uint8Array(12))
    const params = source => ({
      name: 'AES-GCM', iv, tagLength: 128, additionalData: bytes(JSON.stringify([1, source, tag]))
    })
    const sealed = new Uint8Array(await subtle.encrypt(params('自检'), aes, plain))
    const opened = new Uint8Array(await subtle.decrypt(params('自检'), aes, sealed))
    if (opened.length !== plain.length || !plain.every((n, i) => n === opened[i])) return '正文不一致'

    async function rejected(source, data) {
      try {
        await subtle.decrypt(params(source), aes, data)
        return false
      } catch (error) {
        if (error?.name === 'OperationError') return true
        throw error
      }
    }
    if (!await rejected('另一设备', sealed)) return '未拒绝来源篡改'
    sealed[0] ^= 1
    if (!await rejected('自检', sealed)) return '未拒绝密文篡改'
    return '往返和两项篡改检查通过'
  }

  // One missing capability must not hide the other result.
  async function limited(check) {
    let timer
    try {
      return await Promise.race([
        check(),
        new Promise(resolve => { timer = setTimeout(() => resolve('超时'), 1500) })
      ])
    } catch {
      return '检查异常'
    } finally {
      clearTimeout(timer)
    }
  }

  const [cryptoStatus, prf] = await Promise.all([limited(checkCrypto), limited(prfStatus)])
  return '剪桥网页自检\n加密：' + cryptoStatus + '\nPRF：' + prf + '（未验证凭证）'
})().then(result => completion(result), () => completion('剪桥自检：运行异常'))
