# 剪桥 ClipBridge 自部署指南

一台 Windows 电脑和一部 iPhone 通过自己的 HTTPS 服务器交换文本，无需处在同一网络。Windows 可以自动收发，iPhone 需要主动运行快捷指令。每个服务实例只配对一组设备。

## 用户安装

需要 Windows 10/11 x64、一个已指向服务器的域名，以及一台 Linux 服务器。服务器开放 TCP 80、443，确保 A 和已有的 AAAA 记录正确，两个端口没有被其他服务占用。

从[正式版下载页](https://github.com/lnp7-1105/ClipBridge/releases/latest)下载 Windows 和 iPhone 两个 ZIP。手动部署时还需下载服务端 ZIP。用 `SHA256SUMS.txt` 核对文件后再解压。Windows EXE 未做代码签名。

### 1. 部署服务，获取专属地址

**使用 curl 安装**

在服务器的交互终端运行下面的命令。

```sh
curl -fsSL https://raw.githubusercontent.com/lnp7-1105/ClipBridge/main/install.sh | sh
```

请使用带 curl 的交互终端。输入域名后，终端会显示专属连接地址。如需先检查脚本，可下载核对后运行 `sh install.sh`。

- Debian 12/13 和 Ubuntu 22.04/24.04/26.04 的标准 systemd 服务器会自动补装 Python 3、Docker 和 Compose，并启动 Docker。需要安装软件、启动服务或访问受限的本机 Docker 时，请使用 root 或有 sudo 权限的账户。脚本不会将用户加入 Docker 组。
- 脚本优先使用已配置的 APT 软件源。若缺少可用的 Compose v2 插件，会校验签名密钥并添加 Docker 官方 APT 源。遇到需要卸载现有软件的冲突时会停止。
- 其他 Linux 系统需提前准备 Python 3.8+（含 lzma）、本机 Docker 和 Compose v2.17+。

**使用离线安装命令**

如已从源码运行 `python3 selfhost.py --command --out ClipBridge-Install.txt`，可在电脑上打开 `ClipBridge-Install.txt`，全选复制到服务器的交互式 Bash 终端，按回车后输入域名，例如 `sync.example.org`。脚本会在 `~/ClipBridge` 创建私有目录、写入配置并启动服务。已有该目录、同名容器或数据卷时会停止，避免覆盖旧部署。

命令内含压缩的服务端程序，约 31 KB，需 Python 3.8+（含 lzma）和本机 Docker Compose。请只运行可信来源提供的完整命令，内置校验用于检测复制错误。首次启动仍需联网拉取镜像。若终端限制粘贴长度，也可把文本文件上传至服务器，在文件所在目录运行 `sh ClipBridge-Install.txt`。

**使用服务端 ZIP 安装**

ZIP 安装需先准备本机 Docker 和 Compose v2.17+。解压服务端包。在含 `compose.yaml` 的目录创建名为 `.env` 的本地配置文件，仅设置 `CLIPBRIDGE_DOMAIN` 为自己的域名，例如 `sync.example.org`，不带协议、路径或端口。保持该目录私有，不要作为静态网站目录。

在该目录运行一次部署脚本。

```sh
sh register.sh
```

**获取专属地址**

首次部署完成后，**直接复制终端里单独一行的专属连接地址**。它可以登记第一台电脑，**15 分钟内有效，只能使用一次**。请勿分享、截图或粘贴到浏览器。

如果终端会录屏、保存会话或与他人共享，请选择 ZIP 安装并改用 `sh register.sh --file`。脚本会把地址写入部署目录中仅部署账户可读写的 `connection.txt`，登记后可删除。输入或输出不在终端、或环境变量 `CI` 非空时，脚本也会自动使用文件。

如果连接地址过期、泄露或服务重启，尚未登记时可重新运行部署脚本。一键安装的用户可执行 `python3 -I ~/ClipBridge/deploy.py` 重试或重新签发。新地址会立即取代旧地址。已有电脑时脚本不会签发新地址，也不会替换原电脑。单独运行 Compose 不会签发专属地址。

### 2. Windows 连接并配对

打开 Windows 客户端，点「粘贴专属地址」。核对自动填写的域名和端口，点「连接」。电脑登记成功后会直接显示手机配对二维码，无需再到服务器确认。首次签发 HTTPS 证书可能需要一点时间，可先点「测试连接」，测试不会消耗专属地址或发送设备授权、剪贴板内容。

**手动连接或换电脑**时，左侧填域名，右侧填端口，留空默认 443。客户端自动使用 HTTPS。保存后保持配对页打开。一键安装时运行 `python3 -I ~/ClipBridge/deploy.py --approve`，ZIP 安装时在部署目录运行 `sh register.sh --approve`，核对电脑上的 12 位编号。只有一台申请时核对一致再按 `y` 回车，多台时输入对应的完整编号，直接回车取消。确认后电脑自动显示二维码。换机会让原电脑、旧手机和待用二维码失效，并清空服务内存中的交换记录。

管理入口只在服务器的私有 Unix 套接字上可用。新登记保存在 Compose 的 `pairing` 卷中。首次启动脚本只在缺少旧版 `windows.id` 时创建空占位文件。升级请保留原有文件和数据卷。服务优先使用卷内登记。升级时，仅当旧文件与当前域名、卷内的有效手机授权相符时，才沿用旧电脑。丢失数据卷、尚未配对或已撤销手机时，旧文件不能单独授予访问权限，请使用新专属地址或重新确认编号。

Compose 使用官方 Node.js 24 和 Caddy 镜像，无需编译。Caddy 负责申请和续期证书。应用只在共享网络命名空间的回环地址监听，公网只需 80 和 443。首次签发需要时间。回到 Windows 托盘的「服务器设置」测试连接，也可在自己的终端对实际域名检查服务。

```sh
curl --fail --silent --show-error -X POST https://sync.example.org/pilot/health
```

预期返回服务标识 clipbridge、版本 1.0 和你的 HTTPS 地址。失败时先检查 DNS、端口、证书和指纹文件权限。不要关闭证书校验。切勿公开包含配对或请求内容的日志。

### 3. iPhone 扫码

1. 打开 Windows 客户端，电脑指纹通过验证后，未配对时会自动显示二维码。若仍停在「等待服务器确认」，点顶部服务器地址，再点「粘贴专属地址」并连接，或按手动方式核对编号。用 iPhone 相机扫描二维码。核对 Safari 中完整域名和端口，再输入电脑显示的六位码。邀请有效期 90 秒，新配对替换旧手机。
2. 将新下载的 `iphone.access` 保存到「我的 iPhone」。该文件同时包含服务器地址和设备授权，保持私有，不编辑、不分享、不上传云盘。
3. 在 iPhone 解压 `ClipBridge-iPhone-signed.zip`。导入「剪桥临传 1.0」和可选的「剪桥历史 1.0」，分别选择同一份新文件。无需手填服务器地址。可将临传绑定操作按钮。只允许访问你核对过的服务器。
4. 配对成功后，Windows 首次询问是否开启自动同步。选择「暂不开启」会保持暂停，可随时在主界面恢复。开启后，在电脑复制普通中文短句，手机运行临传并粘贴检查。再在手机复制不同短句、运行临传，回电脑粘贴检查。临传可能同时提交手机当前文本，请先用无敏感信息的内容测试。

### 4. 升级、换服与撤销

- 旧版固定域名客户端及单行授权文件不适用。首次换到 1.0 请退出旧客户端，关闭旧版自启，重新连接、配对并导入两份新指令。
- 从托盘进入「服务器设置」更换地址。保存后客户端退出，手动重新打开。每个规范地址使用独立设备身份和同步偏好。换服前如不再使用旧服务，先在旧服务撤销手机。换服后重新扫码并在两份指令中选择新文件。
- 更新服务时保持 Compose 项目名和持久卷不变，保留登记指纹与域名配置，替换程序文件后执行 `docker compose up -d --force-recreate`。不要删除卷或恢复旧配对快照。丢失手机请及时从 Windows 撤销配对。

## 隐私与限制

文本不按字数限制。单次上传的 JSON 请求体最多 1 MiB，超出时整条拒收。手机手动临传不筛选敏感内容，剪贴板为空或格式不支持时只接收。包含当前手机配对授权串时停止。电脑自动发送新复制的纯文本，包括数字、链接和代码。带系统隐私标记、包含本机授权串或专属连接地址标记的内容会跳过。并发复制时优先保护电脑现有内容。暂停同步不能撤回已发出的请求。

服务端处理时能读取正文，没有端到端加密保证。筛选不能识别所有秘密。只使用自己信任的服务器，不传密码、授权文件和其他敏感内容。临传有效期五分钟，已写入系统剪贴板的内容不会自动删除。服务进程另在内存中加密保留最近 20 条已交换文本，最长 30 天，重启、撤销和重新配对会清空。Windows 本机历史仅在进程内存中保留，退出清空。

## 维护者构建

以下命令用于源码包。普通用户安装成品无需运行。准备 Python 3.10+、Rust stable、MinGW-w64 x86_64 GCC 和 binutils、Node.js 24、OpenSSL。将 Cherri 3.0.0 放在 `.pilot-ops/shortcuts/cherri`。

```sh
python3 test_selfhost.py
node --test selfhost.test.mjs
cargo test --locked --manifest-path rust-client/Cargo.toml
bash rust-client/build-windows.sh
python3 shortcuts/build.py --v11
python3 shortcuts/build.py --history
python3 shortcuts/test_access.py
python3 shortcuts/test_v11_workflow.py
python3 shortcuts/test_history_workflow.py
python3 selfhost.py --server --out dist/ClipBridge-Server.zip
python3 selfhost.py --source --out dist/ClipBridge-Source.zip
```

只在隔离测试机上设置 `CLIPBRIDGE_LOOPBACK_TEST=1` 运行 Node 测试，可在回环 8443 验证配对和交换。额外设置 `CLIPBRIDGE_TEST_CADDY` 为本机 Caddy 可执行文件绝对路径可加入回环 9443 临时证书测试。打包命令要求目标文件不存在。

### 本机签名与 GitHub 发布

推荐在维护者自己的电脑上运行。除上述 Python 和 Cherri 外，请把 `curl` 与 `lzfse` 加入 PATH。Linux 的工具版本、下载地址和 SHA-256 见 `.github/workflows/shortcuty.yml`。仅上传时需要已登录的 GitHub CLI（`gh`）。

1. 在项目根目录执行 `python3 iphone_release.py sign`。脚本在临时目录构建并测试临传与历史，从本机将两份未绑定模板发给 Shortcuty 签名，核对摘要和工作流。无需 API 密钥。**两份模板都会发送到第三方服务。**
2. 如果已有两份签名文件，可跳过上一步，执行 `python3 iphone_release.py pack 签名文件所在目录`。目录中应有 `剪桥临传1.0.shortcut` 和 `剪桥历史1.0.shortcut`。此命令离线重建模板、解包并比对动作及导入问题，不会再次请求签名。
3. 两种方式都生成 `dist/ClipBridge-iPhone-signed.zip` 并打印 SHA-256。把校验值纳入该版本的 `SHA256SUMS.txt`。已存在的 ZIP 不会被覆盖。工作流比对不能验证 Apple 签名，发布前请在 iPhone 上验证导入、配对、交换和历史回取。
4. 在 GitHub 准备好对应版本的 Release 后，执行 `python3 iphone_release.py upload --repo OWNER/REPO --tag v1.0.0`，替换为自己的仓库和发布标签。脚本重新核对本地 ZIP，只追加该附件，不创建或发布草稿，不替换同名附件，也不改动其他下载或校验清单。请使用与发布版本相符的源码。

### 备选的 GitHub Actions 签名

GitHub 托管环境曾收到 HTTP 403。遇到拒绝访问时可按上节从本机签名。

1. 将源码包中的隐藏目录 `.github/workflows` 一并放入仓库默认分支。检查两份模板没有绑定个人文件。无需配置 API 密钥。
2. 在 Actions 选择 **Sign iPhone shortcuts with Shortcuty**，点击 **Run workflow** 并选择默认分支。工作流仅手动运行，不发布 Release。它从源码构建并测试两份模板，再依次提交给 [Shortcuty 签名服务](https://github.com/Shortcuty/Signing-Server-API-Documentation)。
3. 校验签名模式、输入和输出摘要、解包后的工作流。允许签名器省略名称和空触发器列表。两份均通过后，从运行页面的 Artifacts 下载 `ClipBridge-iPhone-signed`，保留 7 天。遇到限流请稍后再试，不会自动切换服务。
4. 工作流内容比对不能替代 Apple 的签名验证。发布前在 iPhone 上导入 `剪桥临传1.0.shortcut` 和 `剪桥历史1.0.shortcut`，核对权限提示、配对、双向交换和历史回取。

若不希望向第三方上传模板，可在 Mac 上把两份未签名模板放入 `shortcuts/dist/`，检查后执行 `bash shortcuts/sign.sh`。命令可能访问 Apple 签名服务。

### 备选的 HubSign 签名

使用前在 [RoutineHub](https://routinehub.co/settings) 确认会员包含 HubSign，并取得独立的 HubSign 密钥。普通 API 密钥不可替代。具体要求见[官方签名接口](https://routinehub.co/docs/api/)。

1. 确保源码包中的隐藏目录 `.github/workflows` 已进入仓库默认分支。进入仓库 Settings → Environments，创建 `hubsign` 环境，将允许部署的分支限制为受保护的默认分支。按需开启人工审批。
2. 在该环境的 Environment secrets 中添加 `HUBSIGN_API_KEY`。只在 GitHub 的保密输入框填写实际值，不要放进仓库或聊天。
3. 检查默认分支代码后，在 Actions 选择 Sign iPhone shortcuts with HubSign → Run workflow。工作流从源码构建并测试两份未绑定模板，再将它们提交给 RoutineHub 签名。不会自动发布 Release。
4. 成功后在该次运行的 Artifacts 下载 `ClipBridge-iPhone-signed`，保留期 7 天。容器格式检查不能证明签名有效，发布前仍须在 iPhone 导入并核对动作和目标地址。若不愿向第三方提交模板，可改用上述 Mac 本地签名。

剪桥采用 [MIT 许可证](LICENSE)。分发软件副本或实质性部分时请保留版权和许可声明。
