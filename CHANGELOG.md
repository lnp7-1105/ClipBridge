# 剪桥更新日志

## Android 0.1 CBM1 配对公测 · 2026-12-23

[Android APK 与发布说明](https://github.com/lnp7-1105/ClipBridge/releases/tag/android-v0.1-lab) · [配对和测试步骤](https://github.com/lnp7-1105/ClipBridge/blob/lab/android/android/README.md)

- **多设备中转**　VPS 已部署 CBM1 新增槽。新增 Windows↔Android 槽与旧 iPhone 配对、历史隔离，保留正在使用的 iPhone 环境。
- **Windows**　已更新本机客户端并连通中转。添加手机后，按 Windows 显示的 HTTPS 地址和六位码在 Android 发起配对。
- **Android**　0.1 APK 可下载，最低支持 Android 8.0。首次测试先只配对，确认成功后再用合成的非敏感文本交换。
- **公测下载边界**　当前 GitHub Release 只包含 Android APK，没有公开 Windows CBM1 安装包。需要已更新且显示“添加手机”的 Windows 构建，普通 1.0 Windows 下载版不支持此配对。
- **尚未验证**　Android 真机配对、双向交换和历史回取仍待公测。配对流程之外，Windows 与 Android 的剪贴板交换尚未完成真机联调。

## 1.0 最终版 · 2026-12-21

[下载正式版](https://github.com/lnp7-1105/ClipBridge/releases/latest) · [安装指南](SELFHOST.md) · [源码标签 v1.0.0](https://github.com/lnp7-1105/ClipBridge/tree/v1.0.0)

- **部署**　Linux 服务器支持一条命令安装。在支持的系统上自动补装 Python、Docker 和 Compose，部署完成后直接显示一次性专属连接地址。
- **配对**　Windows 可粘贴专属地址，也可分别填写域名和端口。默认使用 HTTPS。电脑登记后，未配对时先显示二维码，手机扫码并输入确认码后再选择是否启用自动同步。
- **Windows**　更新服务器设置、隐私确认和配对窗口，改进中文字体和状态提示。支持托盘暂停与恢复、登录自启和本机最近 20 条历史。
- **iPhone**　提供已签名的「剪桥临传」和「剪桥历史」。两条指令共用扫码下载的 `iphone.access`，无需手填服务器地址。回取历史时会再次检查剪贴板，避免覆盖刚复制的内容。
- **长文本**　Windows、iPhone 和常驻服务均取消 1,000 字限制。单次上传的 JSON 请求体上限为 1 MiB，包含转义和协议字段。超出时整条拒收。

已完成本版配对的设备可继续使用。使用早期固定地址客户端或单行授权文件的用户，请按[升级说明](SELFHOST.md#4-升级换服与撤销)重新配对。换机或重新配对后，两条快捷指令都要选择新下载的授权文件。
