# 剪桥 ClipBridge

通过自建的 HTTPS 服务，在 Windows 和 iPhone 之间交换文本。两台设备可以使用不同网络。Windows 启用自动同步后，在电脑复制一段文字，运行 iPhone 上的「剪桥临传」即可接收。反过来，在手机复制文字并运行同一条快捷指令，电脑就能收到。

## Android 0.1 配对公测

Android 端已提供 CBM1 多设备实验版，可与 Windows 新增的手机配对槽配对。Android 使用独立槽位，既有 iPhone 配对和历史保持原样。

**[下载 Android 0.1 APK](https://github.com/lnp7-1105/ClipBridge/releases/download/android-v0.1-lab/ClipBridge-Android-0.1-lab.apk)** · [完整测试说明](https://github.com/lnp7-1105/ClipBridge/blob/lab/android/android/README.md) · [版本发布页](https://github.com/lnp7-1105/ClipBridge/releases/tag/android-v0.1-lab)

| 项目 | 说明 |
| --- | --- |
| Android 版本 | Android 8.0 及以上 |
| 配对顺序 | Windows 点“添加手机” → Android 输入 HTTPS 地址和六位码 → 按 Windows 提示确认 |
| 首轮测试 | 先确认配对，再用合成的非敏感文本测试交换 |
| 剪贴板 | 交换和写入需在 Android 应用前台手动触发 |

**Windows 端前置条件**　必须使用带“添加手机”功能的 CBM1 测试构建。当前 Release 只提供 Android APK，没有公开 Windows 安装包；普通 Windows 1.0 下载版不能完成此配对。测试者若暂时没有新版 Windows 客户端，可以先验证 APK 的安装和启动界面。

请勿在测试时重新配对 iPhone 或更换其授权。测试细节、权限边界和已知限制见[Android 测试说明](https://github.com/lnp7-1105/ClipBridge/blob/lab/android/android/README.md)。

## 下载与安装

**1.0 最终版** · [更新日志](CHANGELOG.md) · [安装指南](SELFHOST.md) · [全部下载](https://github.com/lnp7-1105/ClipBridge/releases/latest)

| 下载 | 用途 |
| --- | --- |
| [Windows x64](https://github.com/lnp7-1105/ClipBridge/releases/latest/download/ClipBridge-Windows-x64.zip) | 解压后运行 `ClipBridge.exe`，粘贴专属地址并连接，电脑自动显示配对二维码 |
| [iPhone 已签名快捷指令](https://github.com/lnp7-1105/ClipBridge/releases/latest/download/ClipBridge-iPhone-signed.zip) | 扫码配对后，导入「剪桥临传」和可选的「剪桥历史」 |
| [服务端](https://github.com/lnp7-1105/ClipBridge/releases/latest/download/ClipBridge-Server.zip) | 手动部署时配置域名并运行 `sh register.sh` |
| [源码](https://github.com/lnp7-1105/ClipBridge/releases/latest/download/ClipBridge-Source.zip) | 源码、测试、构建脚本和手动签名工作流 |

下载后可用 [SHA256SUMS.txt](https://github.com/lnp7-1105/ClipBridge/releases/latest/download/SHA256SUMS.txt) 核对文件。Windows 程序未做代码签名。

普通用户无需编译。每个服务实例支持一台 Windows 10/11 x64 电脑和一部 iPhone。自建服务需要一个域名和一台能运行 Docker Compose 的 Linux 服务器。

新部署在 Linux 服务器终端运行下面的命令，回车后输入域名。

```sh
curl -fsSL https://raw.githubusercontent.com/lnp7-1105/ClipBridge/main/install.sh | sh
```

在 Debian 12/13、Ubuntu 22.04/24.04/26.04 上，脚本自动补装 Python、Docker 和 Compose。请使用有 sudo 权限的账户或 root。其他系统需预装 Python 3.8+ 和本机 Docker Compose v2.17+。启动后将终端显示的专属地址粘贴到 Windows 客户端。详见[一键安装说明](SELFHOST.md)。

## 哪些内容会保留

- 只传文本，不按字数限制。单次上传的 JSON 请求体最多 1 MiB。临传内容有效期为五分钟。已写入系统剪贴板的内容不会自动删除。
- [Windows 客户端](rust-client/README.md)在内存中保留最近 20 条本机历史，退出清空。
- [剪桥历史](docs/快捷指令与历史.md)可以取回最近 20 条已交换文本。服务端在内存中加密保留这些记录，最长 30 天。服务重启、撤销配对或更换手机会清空记录。

**服务端处理时能读取正文，剪桥没有端到端加密。** iPhone 手动临传不筛选敏感内容，Windows 会自动发送新复制的纯文本，包括数字、链接和代码。只使用自己信任的服务器，请勿发送密码、授权文件或其他秘密。

## 开发与许可

[构建和测试](SELFHOST.md#维护者构建) · [iPhone 快捷指令](shortcuts/README.md) · [自建部署与反向代理](docs/自建部署.md)

剪桥采用 [MIT 许可证](LICENSE)，允许个人及商业使用。分发软件副本或实质性部分时，请保留版权和许可声明。Windows 依赖见[第三方声明](THIRD-PARTY-NOTICES.txt)。
