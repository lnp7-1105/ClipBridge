# 剪桥 ClipBridge · 剪贴板交换实验

[v1.0.0 版本清单与恢复说明](RESTORE.md) · [旧版安装包与计时测试](archive/)

[1.1 Windows Rust 候选版安装与回滚](rust-client/README.md) · [测试报告与真机清单](rust-client/验证与交接.md)。HK OPT 已升级常驻服务，iPhone 可直接导入[剪桥临传 1.1 签名版](shortcuts/dist/剪桥临传1.1.shortcut)。以下为旧版说明。

当前使用 [Windows 与 iPhone 五分钟临传](五分钟临传.md)。其他平台见[产品待办](产品约定.md)。中转服务在处理时能看到正文，联调时请避免私人内容。

## 五分钟临传

**iPhone 精简版**　[剪桥临传精简版](剪桥临传精简版.shortcut) 沿用原 Windows 临传版、服务端和配对。导入时选原来的 `iphone.access`，如用操作按钮，请指向新指令。旧包保留。两个版本均会上传当前短文本，避免复制密码等敏感信息。

精简版共 75 个动作，预检直接发送空 JSON 对象。原始读取、上传前复核和写入前复核都保留。两次复核只在摘要匹配时继续。若网络等待期间剪贴板内容已变，后续发送或写入会跳过。仅格式变化仍可能无法识别。

常驻入口为 `node pilot.mjs serve-text`。它持续接受已配对设备的手动操作，正文仍按首次发布时间在五分钟后失效。实际启停与核验记录见[联调日志](双端联调.md#联调日志)。

使用 [Windows 免安装版](ClipBridge-Text.exe) 和 [剪桥临传精简版](剪桥临传精简版.shortcut)。原[临传套件](ClipBridge-Text.zip)中的两端程序也兼容。原配对可沿用，客户端不会自动上传或启动服务。

每条 1 至 1000 个 Unicode 码点，只在内存中加密暂存。常驻和限时临传均关闭历史与回取。启动入口默认只绑定回环，外部部署依赖现有网络隔离、端口放行和服务管理配置。旧 `start-text` 与固定样例 `start` 仍限 20 分钟。各模式互斥，客户端不自动回退。

[常驻服务端离线包](ClipBridge-Resident-Server.tar.gz) 包含 9 个运行文件和 `SHA256SUMS`，不含配对、凭据、证书或系统配置。部署前在独立目录核对清单，保留旧程序及服务和防火墙配置供回滚。原[限时服务端包](archive/ClipBridge-Text-Server.tar.gz)不支持常驻入口。切勿用旧归档覆盖配对状态。

| 新版 POST 接口 | 契约 |
|---|---|
| `/pilot/v2/ready` | 空 JSON 对象。签发仅属于当前设备的一次性操作许可，下一次预检使旧许可失效。 |
| `/pilot/v2/swap` | 使用许可提交一条新文本，返回对端有效内容或空字符串。 |
| `/pilot/v2/pull` | 只提交许可，不发送剪贴板。 |
| `/pilot/v2/ack` | Windows 在写入完成后用同一许可确认本次收取。iPhone 下次提交已收内容时隐式确认。 |
| `/pilot/v2/diagnostics` | 常驻版和[临时诊断包](archive/ClipBridge-Text-Auth-Server.tar.gz)提供。Windows 鉴权后附加请求头 `X-ClipBridge-Diagnostics: auth-v1`，提交空 JSON 对象。只读，独立限流每分钟 30 次。 |

失联重试复用原操作，服务端只在原回复尚未过期时重发。每台设备用会话内随机密钥生成候选内容摘要，连续空拉取不清除未确认的摘要。确认写入或提交新的原文后缩小候选范围。重新配对、撤销、退出均丢弃当次临传状态。

### 临传鉴权日志

常驻版和限时诊断版只记录匹配的交换路由。查询不触发预检、不消耗许可、不收发剪贴板。每类身份各保留最近 32 条，五分钟到期，仅在进程内存中保存。换绑、撤销和会话结束清空。不保存 URL、IP、请求头、正文、凭据、配对信息或内容摘要。不要将原始鉴权请求或设备授权复制到命令行或日志。

在已登记的 Windows 用户下，从项目根目录执行一次[只读查询](windows-app/Read-Diagnostics.ps1)。仅用于已获授权的服务诊断。脚本校验现有临传版 EXE，复用客户端的 HTTPS 设置并检查返回字段。若程序版本不符、设备身份缺失或响应不符合约定，脚本退出。成功时仅输出一份脱敏 JSON。

```powershell
powershell.exe -NoProfile -NonInteractive -File .\windows-app\Read-Diagnostics.ps1 -Read
```

在离线环境可运行 `powershell.exe -NoProfile -NonInteractive -File .\windows-app\Diagnostics.Tests.ps1`。测试使用临时合成身份和模拟 HTTP 处理器，不会读取个人身份或连接服务器。

- `elapsedMs` 与 `atMs` 均相对本轮服务启动时间。`seq` 按到达顺序递增，换绑或撤销后重新计数。
- `device` 为 `windows`、`iphone` 或 `unknown`。后者只能区分未携带授权、格式错误和凭据不匹配，无法从中判定发送设备。
- `stage` 区分预检、交换、只接收、确认和旧版接口。未出现事件时，仍需考虑本地提前退出、网络、TLS、路径不匹配、到期和队列容量。
- `status` 为服务端准备的 HTTP 状态码，尚未准备时为 0。仅成功交换和只接收会携带 `published` 与 `returned`，分别表示本次发布了新文本、回复含有非空文本。`delivery` 区分等待、服务端完成写出和提前断开。即使显示 `finished`，也无法据此确定手机收到或改写了剪贴板。

### 构建和隔离验收

- 精简版使用 `py -X utf8 shortcuts/build.py --lite` 构建，设置测试进程环境变量 `CLIPBRIDGE_LITE=1` 后运行下方快捷指令和回环测试。签名包对应 `shortcuts/verify.py --lite`。旧版的 `--text` 和未设置该变量时的测试保持原样。

- Windows PowerShell 运行 `./windows-app/build-text.ps1`，在本机编译 .NET Framework 4.8 免安装程序、校验依赖、运行两组 C# 测试并离屏渲染窗口。EXE 未做代码签名。
- 在 `.pilot-ops/shortcuts` 准备 Cherri 3.0.0 后运行 `py -X utf8 shortcuts/build.py --text` 和 `py -X utf8 shortcuts/test_text_workflow.py`。构建不联网。签名须单独授权，收到签名包后在有 LZFSE 解码器的环境运行 `shortcuts/verify.py --text`，比对输入、输出哈希以及解包后的工作流。
- 使用 Node.js 24 和 OpenSSL 运行 `node --test pilot.test.mjs cloud.test.mjs`。Windows 构建好两端产物后可在本次测试进程设置 `CLIPBRIDGE_TEXT_E2E=1`，覆盖合并 EXE、编译后动作模拟及真实回环 HTTPS。该测试不启动真实客户端入口，不读取设备授权或系统剪贴板。模拟执行无法证明 iOS 真机表现。

## 固定样例旧版

2026-12-18 样例联调中 Windows 已发布 C，iPhone 已提交 B，手机仍粘贴出 B。历史不能证明手机收到的实时回复，见[联调日志](双端联调.md#联调日志)。

测试只用合成数据，不接触系统剪贴板或外部服务。`node --test pilot.test.mjs` 在 Linux 和 Windows 上使用 OpenSSL 生成临时证书，监听本机回环随机端口，结束后关闭。Windows 未找到 OpenSSL 时会跳过 HTTPS 用例，请核对跳过数。Windows 的 init、pair、revoke 和 history 均不访问系统剪贴板。不要把 pilot-private、状态目录或授权文件打包或提交。

### 扫码配对联调

Windows 推荐直接使用 [ClipBridge.exe](ClipBridge.exe)。免安装版在 [windows-app](windows-app) 中实现，不需要 Node.js 或 PowerShell。使用 .NET Framework 4.8、WinForms 和合并到 EXE 中的 QRCoder 1.6.0。构建机具备 Mono 6.12、mcs、WinForms、libgdiplus、curl 和 unzip 时，执行 `bash windows-app/build.sh`，脚本会校验 NuGet 包并运行隔离测试。用户已在 Windows 真机试用，双向交换仍在排查。EXE 未做代码签名。

Windows 使用本机生成的随机授权，管理员仅登记 `windows.id`。联调客户端固定连接 HK OPT 的 8443。短期邀请放在 URL 片段中，页面打开即清理片段，配对确认需同源表单及电脑显示的六位数。手机授权通过下载响应交付，服务端仅在状态文件中记录与电脑指纹绑定的摘要。旧版 Node.js 客户端使用 qrcode-generator 2.0.4。两个客户端均在本地生成二维码，身份相互独立。窗口、手机保存及撤销操作见[双端联调](双端联调.md)。

服务主机需 Node.js 24、仅服务进程可读的 pilot-private/windows.id、server.key、chain.pem，以及独占、可写、受保护的 STATE_DIRECTORY。默认状态目录是工作目录下的 pilot-private/state。只运行一个服务进程。测试环境可用 `node pilot.mjs prepare` 生成本机测试电脑授权及登记指纹，`node pilot.mjs start` 默认仅监听回环 8443。自建时还需明确配置相同的 CLIPBRIDGE_ORIGIN 和客户端 pilotOrigin，禁止将正式授权用于自建测试。服务停止后样例消失，撤销记录保留。不要还原旧状态文件或重新启用旧凭证。

## 首版云端原型

在项目根目录执行 `node --test cloud.test.mjs`，无需安装依赖。运行 `node --test *.test.mjs` 可复核所有实验，包含下文所述 Python 互通和 Linux 下的 [TLS 内存流测试](privacy.test.mjs)，请核对跳过数。

- [云端服务](cloud.mjs)在内存中处理请求，使用一次性邀请和按设备撤销的授权。只有双重确认的普通文本可入历史。默认没有自动分类能力，未确认文本手动临传。
- [信封加密](cloud-keys.mjs)由模拟 KMS 包裹每组随机数据密钥。存储快照只含普通密文历史和必要元数据，重建服务不会恢复实时值或临时回复。原型没有网络监听、真实数据库、后台定时器或生产 KMS。
- [客户端参考](cloud-client.mjs)模拟两个入口，历史列表只取预览和版本号，选中后另取全文。尚未验证 iPhone 端授权和防回传状态。旧版样例不代表当前服务接口。

## 早期端侧实验与固定样例

```sh
cd /home/dev/clipbridge
node --test lab.test.mjs
node sample.mjs
```

第二条命令运行测试。第三条命令用 22 条虚构文本走完加密、入库、回取、解密，输出供快捷指令使用的 20 条 JSON。仓库内的 history-demo.json 就是这份输出。禁止把样例生成器接入真实数据。

### 端侧实验的交换与历史

- 每个同步组用一个独立的 Relay 模拟云端中心，以 connect 返回的对象模拟已授权的设备。没有实现外部鉴权、配对、撤销和网络服务。lab.test.mjs 中的 Shared history 用例模拟 Windows 发布后不再参与，次日手机能主动回取旧记录，其他设备仍能交换新内容。实验中的中心进程始终存活，未验证服务重启或真实断网。
- 每次点击将当前文本与本机上次发送、接收或历史回取后记住的摘要比较。有新文本时，服务端一次操作取出该设备尚未读过且有效的 A，再以 B 更新最新值，返回 A。其他设备此后获取 B。客户端收到 A 后再按不会发回 A。桌面自动发布只写不读，接收通过单独拉取模拟。
- 手机首次手动调用若有文本会视为同意发送，包括手机之前复制但从未同步的旧文本。快捷指令看不到原始复制时刻时，旧文本和刚复制的同一段文本无法区分。相同文本再次复制也无法仅凭内容区分。实验提供纯接收与显式重发选项，未增加产品入口。
- 操作按设备串行，上一笔响应丢失时用同一编号重试。以首次提交时刻为准，满 30 秒实时消息及重试结果不可回取。进程内用 sweep 模拟清理，测试推进虚拟时钟时执行；实际服务需要独立的定时清理与存储过期策略。过期不抹除已经写到设备的剪贴板。
- 历史按账号内的带密钥摘要去重，最近一次普通发布排在最前。保留 1 至 30 天，手机默认读取 20 条，回取从原版本读全文，不改变云端、顺序或寿命。历史写回只影响本机，主动重发可通过 resend 表达。
- 手动允许任何文本。只有调用方明确标为 ordinary 的文本可以自动发出或进历史。未分类和标记敏感的文本仅能手动临时传输。这里验证分类后的行为，没有实现自动识别。若客户端把敏感文本误标为普通，仍会进入历史。没有历史记录也不等于系统剪贴板管理器不会另行保存内容。

### 模拟两次独立的快捷指令运行

运行 `node --test runs.test.mjs`。用 `Device.slot(id, relay, root, now)` 为一个账号的一台设备保留一次授权，每次长按或回取调用 `slot.open()` 取得新实例。两个入口共用本机状态。仅浏览列表不改变实时已读状态，明确回取同一条可以重复。

- 若 `run.hasPending` 为真，先调用 `run.recover(current)`，本次到此结束。恢复只带原请求编号和跳过标志，不发送原剪贴板内容，也不提交现在新复制的文字。若中转已提交，取回仍有效的原结果；未到达则跳过原编号，不消费后来的消息。断网可在下次继续恢复，旧实例不能再应用迟到的结果。
- 若没有待确认操作，长按走 `run.sync(current, options)`，历史选取走 `run.recall(version)`。已发、已收和回取内容都按本机带密钥摘要防回传。临时消息即使被放入历史响应也会被客户端拒绝。
- 这里用同一进程内的共享对象模拟本机保护存储。待确认记录只保留编号、操作方式和发送前的摘要，不保留正文或密文。当前实例在交换期间仍会持有加密请求，中转按原规则短时保留密文。没有实现系统钥匙串、跨进程恢复或真实剪贴板写入与本机状态更新之间的崩溃恢复。

### 端侧实验的加密边界

[设备端加密](本端加密.md)和[可信电脑代理](隐私方案研究.md)仅作早期对照，首版范围见[产品约定](产品约定.md)。跨语言互通实验另需 Python 3 和 cryptography，运行 `node --test interop.test.mjs`。通行密钥实验使用模拟输入，未调用 iPhone、iCloud 或真实认证器。

device.mjs 用 Node 内置密码库，假设各设备已经安全共享同一份随机根密钥。测试中每次随机生成，进程结束即丢弃。HKDF 分离 AES-256-GCM 和 HMAC 去重用途，来源与去重标记作为附加认证数据。中转可以看见来源、时间、长度以及普通文本重复关系。设备用本机带密钥指纹记住最近 128 个不同的已认证实时接收包或明确回取包，拒绝这些包再次实时写入。重新加密的同文仍可接收。首次看到的旧包、已移出集合的包以及本机状态回滚仍需防护。

本端实验没有证明 iPhone 快捷指令能原生保管密钥、运行同一加密实现或重启后恢复状态。实验中的本端密钥不得上传。首版无需运行 Safari 加密自检。

## iPhone 原生快捷指令验证（待真机执行）

先看 [iPhone 验证说明](iPhone验证.md)。独立的 [Safari 加密自检脚本](iphone-probe.js) 不读写剪贴板，也不会创建或使用通行密钥。本机可运行 `node --test iphone-probe.test.mjs` 检查脚本逻辑，不能替代真机验证。

连续按键和历史回取实验只用合成内容，执行会改写当前剪贴板。[history-demo.json](history-demo.json) 是可读测试数据，不能直接安装。以下操作名随系统语言可能略有变化。

### 制作「剪桥历史演示」

1. 将 history-demo.json 的完整 JSON 放进原生「快捷指令」新建指令的「文本」动作。也可在「文件」里选取本地样例文件，使用「从输入中获取文本」代替。
2. 添加「从输入中获取词典」，把输出命名为“历史”。从“历史”取词典值 labels，传给「从列表中选取」，关闭多选。
3. 再从原词典“历史”取值 values，得到“正文表”。从“正文表”按键取值，键使用上一步列表的选中项变量，勿使用摘要作为正文。
4. 仅在查到正文时执行「拷贝至剪贴板」，开启「仅本地」。可把该快捷指令绑定到轻点背面。取消选择或查不到正文时，原剪贴板应保持不变。
5. 在备忘录中触发并粘贴。第 02、03 项分别以（甲）、（乙）结尾，第 04 项有三行，第 06 项是完整的 `https://example.org/clipboard`，第 07 项是三行代码，第二行开头有两个空格。第 20 项应是最后一项。

列表按 `labels` 数组排序。预览只显示前 28 个字素簇，换行和连续空白会折叠。Apple 的[获取词典值](https://support.apple.com/zh-cn/guide/shortcuts/apdf01294032/ios)支持用英文句点访问嵌套数据。为避免歧义，显示键中的英文句点替换为全角句点，正文保留原样。

相关资料：[Apple 的剪贴板与列表动作](https://support.apple.com/zh-cn/guide/shortcuts/-apd081d9d61f/ios)、[网页脚本的运行上下文](https://support.apple.com/en-asia/guide/shortcuts/apdb71a01d93/ios)、[Apple 的快捷指令签名说明](https://support.apple.com/en-gb/guide/shortcuts-mac/apd455c82f02/mac)。
