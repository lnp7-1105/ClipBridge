# 剪桥 ClipBridge

通过自建的 HTTPS 服务，在 Windows 和 iPhone 之间交换短文本。两台设备可以使用不同网络。Windows 启用自动同步后，在电脑复制一段文字，运行 iPhone 上的「剪桥临传」即可接收。反过来，在手机复制文字并运行同一条快捷指令，电脑就能收到。

## 安装 v1.0

普通用户无需编译。每个服务实例支持一台 Windows 10/11 x64 电脑和一部 iPhone。自建服务需要一个域名和一台能运行 Docker Compose 的 Linux 服务器。

| 发布附件 | 用途 |
| --- | --- |
| `ClipBridge-Windows-1.0.0-x64.zip` | 解压运行，填写你的 HTTPS 地址并导出登记指纹 |
| `ClipBridge-Server-1.0.0.zip` | 放入登记指纹，配置域名，用 Docker Compose 启动 |
| `ClipBridge-iPhone-1.0.0-signed.zip` | 扫码配对后，导入「剪桥临传」和可选的「剪桥历史」 |
| `ClipBridge-Source-1.0.0.zip` | 源码、测试、构建脚本和手动签名工作流 |

先用发布附件中的 `SHA256SUMS.txt` 核对下载文件，再按[自部署指南](SELFHOST.md)完成安装和双向测试。Windows 程序未做代码签名。两份快捷指令已签名并比对工作流，尚待 iPhone 真机导入验证。

## 哪些内容会保留

- 单条最多 1000 个 Unicode 码点，仅支持文本。临传内容有效期为五分钟。已写入系统剪贴板的内容不会自动删除。
- [Windows 客户端](rust-client/README.md)在内存中保留最近 20 条本机历史，退出清空。
- [剪桥历史](docs/快捷指令与历史.md)可以取回最近 20 条已交换文本。服务端在内存中加密保留这些记录，最长 30 天。服务重启、撤销配对或更换手机会清空记录。

**服务端处理时能读取正文，剪桥没有端到端加密。** 只使用自己信任的服务器。筛选规则可能漏掉敏感信息，请勿发送密码、授权文件或其他秘密。

## 开发与许可

本仓库将两个签名工作流作为示例存放在 `docs/workflows/`，默认未启用。Release 附件 `ClipBridge-Source-1.0.0.zip` 含可供维护者配置的完整工作流。

[构建和测试](SELFHOST.md#维护者构建) · [iPhone 快捷指令](shortcuts/README.md) · [自建部署与反向代理](docs/自建部署.md)

剪桥采用 [MIT 许可证](LICENSE)，允许个人及商业使用。分发软件副本或实质性部分时，请保留版权和许可声明。Windows 依赖见[第三方声明](THIRD-PARTY-NOTICES.txt)。
