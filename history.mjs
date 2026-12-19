const graphemes = new Intl.Segmenter('zh', { granularity: 'grapheme' })

function preview(text) {
  const parts = []
  for (const { segment } of graphemes.segment(text.replace(/\s+/gu, ' ').trim())) {
    if (parts.length === 28) return parts.join('') + '…'
    parts.push(segment)
  }
  return parts.join('')
}

// The numeric prefix makes equal previews unambiguous even in a flat Shortcuts list.
// Cloud listings map previews to versions. Only the legacy local demo embeds
// the complete text of every selectable item.
export function shortcutList(rows, valueFor = row => row.text) {
  const labels = []
  const values = Object.create(null)
  for (const row of rows.slice(0, 20)) {
    const { source, text } = row
    const index = String(labels.length + 1).padStart(2, '0')
    // Get Dictionary Value supports dotted paths. Only change the display key.
    const label = (index + ' · ' + source + ' · ' + preview(text)).replaceAll('.', '．')
    labels.push(label)
    values[label] = valueFor(row)
  }
  return { labels, values }
}
