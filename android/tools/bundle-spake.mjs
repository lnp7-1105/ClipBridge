import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFile, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { build } from '../../shortcuts/offline-probe/node_modules/esbuild/lib/main.js'

const { outputFiles: [{ text: source }] } = await build({
  entryPoints: [fileURLToPath(new URL('spake-page.mjs', import.meta.url))],
  bundle: true, write: false, platform: 'browser', target: 'chrome80', minify: true,
  legalComments: 'none'
})
assert.doesNotMatch(source, /<\/script|\b(fetch|XMLHttpRequest|WebSocket|localStorage|sessionStorage|indexedDB|cookie|eval)\b/i)
const hash = createHash('sha256').update(source).digest('base64')
const page = '<!doctype html><html><head><meta charset="utf-8">' +
  '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; ' +
  "base-uri 'none'; form-action 'none'; script-src 'sha256-" + hash + "'\">" +
  '<title></title></head><body><script>' + source + '</script></body></html>\n'
const root = new URL('../app/src/main/assets/', import.meta.url)
const files = [['cbp1.html', page]]
for (const pkg of ['curves', 'hashes']) {
  const license = await readFile(new URL(
    '../../shortcuts/offline-probe/node_modules/@noble/' + pkg + '/LICENSE', import.meta.url), 'utf8')
  files.push(['noble-' + pkg + '-LICENSE.txt', license.replace(/\r\n/g, '\n')])
}
for (const [name, expected] of files) {
  const path = new URL(name, root)
  if (process.argv.includes('--check')) {
    assert.ok((await readFile(path, 'utf8')).replace(/\r\n/g, '\n') === expected,
      'Regenerate the pinned SPAKE asset or license.')
  } else {
    await writeFile(path, expected)
  }
}
