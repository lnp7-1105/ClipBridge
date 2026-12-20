# 剪桥 ClipBridge v1.0 自部署指南

一台 Windows 电脑和一部 iPhone 通过自己的 HTTPS 服务器交换短文本，无需处在同一网络。Windows 可以自动收发，iPhone 需要主动运行快捷指令。每个服务实例只配对一组设备。

## 用户安装

需要 Windows 10/11 x64、一个已指向服务器的域名，以及带 Docker Compose v2.17+ 的 Linux 服务器。服务器开放 TCP 80、443，确保 A 和已有的 AAAA 记录正确，两个端口没有被其他服务占用。

从 v1.0 的发布附件下载 Windows、服务端和 iPhone 三个 ZIP。用 `SHA256SUMS.txt` 核对文件后再解压。Windows EXE 未做代码签名。

### 1. Windows 指定服务器

解压 `ClipBridge-Windows-1.0.0-x64.zip`，启动 `ClipBridge-1.0.0-x64.exe`，输入自己的地址，例如 `https://sync.example.org`。只接受 HTTPS 域名，可指定端口，不能加路径、账号或查询参数。下面的 Compose 方案使用默认 443。

- 已有服务器时，点「测试连接」确认版本和地址。测试不会上传剪贴板或设备授权。
- 首次部署时，先保存地址并确认提示。暂不启用自动同步，从托盘菜单导出登记指纹 `windows.id`。将此文件原样传到服务器。不要上传设备身份文件。

### 2. 服务器启动

解压 `ClipBridge-Server-1.0.0.zip`。在含 `compose.yaml` 的目录放入 `windows.id`，确保容器内的 node 用户可读这个登记指纹。创建名为 `.env` 的本地配置文件，仅设置 `CLIPBRIDGE_DOMAIN` 为自己的域名，例如 `sync.example.org`，不带协议、路径或端口。保持该目录私有，不要作为静态网站目录。

```sh
docker compose config -q
docker compose up -d
docker compose ps
```

Compose 使用官方 Node.js 24 和 Caddy 镜像，无需编译。Caddy 负责申请和续期证书。应用只在共享网络命名空间的回环地址监听，公网只需 80 和 443。首次签发需要时间。回到 Windows 托盘的「服务器设置」测试连接，也可在自己的终端对实际域名检查服务。

```sh
curl --fail --silent --show-error -X POST https://sync.example.org/pilot/health
```

预期返回服务标识 clipbridge、版本 1.0 和你的 HTTPS 地址。失败时先检查 DNS、端口、证书和指纹文件权限。不要关闭证书校验。切勿公开包含配对或请求内容的日志。

### 3. iPhone 扫码

1. Windows 申请配对，手机扫描二维码。核对 Safari 中完整域名和端口，再输入电脑显示的六位码。邀请有效期 90 秒，新配对替换旧手机。
2. 将新下载的 `iphone.access` 保存到「我的 iPhone」。该文件同时包含服务器地址和设备授权，保持私有，不编辑、不分享、不上传云盘。
3. 在 iPhone 解压 `ClipBridge-iPhone-1.0.0-signed.zip`。导入「剪桥临传 1.0」和可选的「剪桥历史 1.0」，分别选择同一份新文件。无需手填服务器地址。可将临传绑定操作按钮。只允许访问你核对过的服务器。
4. 启用 Windows 自动同步。电脑复制普通中文短句，手机运行临传并粘贴检查。再在手机复制不同短句、运行临传，回电脑粘贴检查。临传可能同时提交手机当前文本，请先用无敏感信息的内容测试。

### 4. 升级、换服与撤销

- 旧版固定域名客户端及单行授权文件不适用。首次换到 1.0 请退出旧客户端，关闭旧版自启，重新登记指纹、配对并导入两份新指令。
- 从托盘进入「服务器设置」更换地址。保存后客户端退出，手动重新打开。每个规范地址使用独立设备身份和同步偏好。换服前如不再使用旧服务，先在旧服务撤销手机。换服后登记新指纹、重新扫码并在两份指令中选择新文件。
- 更新服务时保持 Compose 项目名和持久卷不变，保留登记指纹与域名配置，替换程序文件后执行 `docker compose up -d --force-recreate`。不要删除卷或恢复旧配对快照。丢失手机请及时从 Windows 撤销配对。

## 隐私与限制

仅交换不超过 1000 个 Unicode 码点的短文本。手机剪贴板为空或不符合发送条件时只接收。电脑自动筛选可能跳过数字、链接和代码。并发复制时优先保护电脑现有内容。暂停同步不能撤回已发出的请求。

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
python3 selfhost.py --server --out dist/ClipBridge-Server-1.0.0.zip
python3 selfhost.py --source --out dist/ClipBridge-Source-1.0.0.zip
```

只在隔离测试机上设置 `CLIPBRIDGE_LOOPBACK_TEST=1` 运行 Node 测试，可在回环 8443 验证配对和交换。额外设置 `CLIPBRIDGE_TEST_CADDY` 为本机 Caddy 可执行文件绝对路径可加入回环 9443 临时证书测试。打包命令要求目标文件不存在。

### 本机签名与 GitHub 发布

推荐在维护者自己的电脑上运行。除上述 Python 和 Cherri 外，请把 `curl` 与 `lzfse` 加入 PATH。Linux 的工具版本、下载地址和 SHA-256 见 `.github/workflows/shortcuty.yml`。仅上传时需要已登录的 GitHub CLI（`gh`）。

1. 在项目根目录执行 `python3 iphone_release.py sign`。脚本在临时目录构建并测试临传与历史，从本机将两份未绑定模板发给 Shortcuty 签名，核对摘要和工作流。无需 API 密钥。**两份模板都会发送到第三方服务。**
2. 如果已有两份签名文件，可跳过上一步，执行 `python3 iphone_release.py pack 签名文件所在目录`。目录中应有 `剪桥临传1.0.shortcut` 和 `剪桥历史1.0.shortcut`。此命令离线重建模板、解包并比对动作及导入问题，不会再次请求签名。
3. 两种方式都生成 `dist/ClipBridge-iPhone-1.0.0-signed.zip` 并打印 SHA-256。把校验值纳入该版本的 `SHA256SUMS.txt`。已存在的 ZIP 不会被覆盖。工作流比对不能验证 Apple 签名，发布前请在 iPhone 上验证导入、配对、交换和历史回取。
4. 在 GitHub 准备好对应版本的 Release 后，执行 `python3 iphone_release.py upload --repo OWNER/REPO --tag v1.0`，替换为自己的仓库和发布标签。脚本重新核对本地 ZIP，只追加该附件，不创建或发布草稿，不替换同名附件，也不改动其他下载或校验清单。请使用与发布版本相符的源码。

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
