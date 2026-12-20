import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import test from 'node:test'
import { sign } from './hubsign.mjs'

const binary = Buffer.from('bplist00-test')
const key = randomUUID()

test('send only a named template over HTTPS without following redirects', async () => {
  for (const name of ['剪桥临传1.0', '剪桥历史1.0']) {
    const output = Buffer.from('AEA1' + 'x'.repeat(100))
    const result = await sign(name, binary, key, async (url, options) => {
      assert.equal(url, 'https://routinehub.co/api/v1/sign-shortcut')
      assert.equal(options.redirect, 'error')
      assert.equal(options.method, 'POST')
      const form = options.body
      assert.deepEqual([...form.keys()].sort(), ['api_key', 'shortcut_file', 'shortcut_name'])
      assert.ok(form.get('api_key') === key)
      assert.equal(form.get('shortcut_name'), name)
      assert.deepEqual(Buffer.from(await form.get('shortcut_file').arrayBuffer()), binary)
      return new Response(output)
    })
    assert.deepEqual(result, output)
  }
})

test('stop before upload on missing key or unexpected input', async () => {
  for (const args of [['剪桥临传1.0', binary, ''], ['other', binary, key], ['剪桥历史1.0', Buffer.alloc(0), key]])
    await assert.rejects(sign(...args, assert.fail), /请在|需要未签名/)
})

test('reject membership errors, redirects and non-shortcut replies without exposing responses', async () => {
  for (const status of [200, 302, 401, 402, 403, 500]) {
    const send = async () => new Response(JSON.stringify({ message: key }), { status })
    await assert.rejects(sign('剪桥临传1.0', binary, key, send),
      e => !e.message.includes(key) && (status !== 402 || e.message.includes('会员')))
  }
})
