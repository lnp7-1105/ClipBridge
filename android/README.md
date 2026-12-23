# 剪桥 Android 实验客户端

这是 CBX1 多设备草案中的新增手机端。Android 与 Windows 使用新增槽的 `/lab/cbm1` 接口，旧 iPhone 配对与历史保持独立。

## 前台操作

1. 先在已更新的 Windows 客户端点击“添加手机”。把 Windows 显示的 HTTPS 中转地址和六位码填入 Android，保留前导零，再按 Windows 提示确认配对。首次测试只做配对，确认成功后再使用合成的非敏感文本测试交换。
2. 配对成功后，复制一项非敏感纯文本，回到剪桥，点「交换当前剪贴板」。保持应用在前台。每端文本上限为 256 KiB。如果提交后收不到有效回执或手机无法写入，请检查两端。应用不会自动重试。
3. 点「读取历史列表」获取预览。选择一项后才获取正文，点「复制这条正文」才写入剪贴板。历史授权和撤销由 Windows 管理。
4. 更换配对前，先在 Windows 撤销 Android 的新增槽，再在 Android 点「忘记本机配对」。若电脑可能已确认新增配对而手机无法保存，先撤销该新增槽再重配。

Android 会把通过应用写入的剪贴板标为敏感，系统支持时可抑制剪贴板预览。应用也会拒绝主动发送标为敏感的内容。手机写入前会在前台复核原快照，写入后回读。Android 未提供跨应用原子剪贴板交换，复核与写入之间仍有竞争窗口。

## 构建与离线测试

需要 JDK 17、Gradle 8.11.1、AGP 8.9.2、Android SDK 35 和 Build-Tools 35.0.0。应用最低支持 API 26。Android SDK 和依赖准备完成后，在仓库根目录运行

```sh
gradle -p android --offline testReleaseUnitTest assembleRelease
npm ci --prefix shortcuts/offline-probe
node --test android/test/spake-page.test.mjs
node android/tools/bundle-spake.mjs --check
```

Release APK 产物为 `android/app/build/outputs/apk/release/app-release-unsigned.apk`。上述测试使用合成协议数据和剪贴板替身。需要另外验证 Android 运行时的 UI、WebView、Keystore、焦点策略和系统剪贴板。

## 配对材料的边界

- 数字配对沿用 `shortcuts/offline-probe/spake.js` 和其锁定依赖。资产已生成并附依赖许可证。更新资产时，先确保根仓库现有的 npm 依赖符合 `shortcuts/offline-probe/package-lock.json`，再运行 `node android/tools/bundle-spake.mjs`。Android 构建无需运行 npm。
- WebView 使用内存页面、CSP 哈希、资源拦截和关闭网络及文件访问的设置。页面没有 JavaScript bridge，也不会将校验材料写进 DOM。Android 从一次 JavaScript 求值读取公开 proof、临时密钥和预期确认值，HTTPS 只发送公开 proof。
- 访问凭据、两把方向密钥和绑定的 origin 只在配对回执通过后保存。记录位于 `noBackupFilesDir`，用 Android Keystore 中的 AES-GCM 密钥加密。应用不提供文件导入、导出或分享。唯一可从外部启动的组件是启动页，页面不读取 Intent 数据。记录与历史正文不进入日志。
- 原生 HTTPS 使用系统信任和主机名验证，禁用重定向、明文连接和响应缓存。没有自签名证书豁免。离线测试没有使用真实中转、账号或剪贴板。Android 与 Windows 双设备测试需使用合成文本，不要改动既有 iPhone 配对。
