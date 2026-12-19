// All data below are synthetic. Never connect this fixture generator to a real account.
import { randomBytes } from 'node:crypto'
import { Device } from './device.mjs'
import { Relay } from './relay.mjs'
import { shortcutList } from './history.mjs'

const sources = ['Windows', 'Mac', 'Android', 'iPhone']
const root = randomBytes(32)
const relay = new Relay()
const devices = sources.map(name => new Device(name, relay, root))
const reader = new Device('Reader', relay, root)
const prefix = '跨设备剪贴板演示｜两条记录的开头完全相同，请验证选择后能拿到全文'
const texts = [
  '第一条旧记录，应被截掉', '第二条旧记录，应被截掉',
  '最后一项也可以选择', '记得带伞', 'The quick brown fox', '跨设备文本',
  '周五复盘', 'Android 分享', '备忘录', '文档草稿', '离线测试',
  '试试复制带有空格  的句子', '四端共享', '午饭时间', '周末去海边', 'if (item.ok) {\n  show(item.text)\n}',
  'https://example.org/clipboard', '中文、English、🎈', '第一行\n第二行\n第三行',
  prefix + '（乙）', prefix + '（甲）', '最近一条，测试成功'
]
texts.forEach((text, i) => devices[i % devices.length].sync(text, { kind: 'ordinary' }))
console.log(JSON.stringify(shortcutList(reader.history()), null, 2))
