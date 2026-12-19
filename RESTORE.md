# 剪桥 v1.0.0 本地基线

按[五分钟临传](五分钟临传.md)操作。备份中的 runtime 目录保存以下三个文件。

- Windows 使用 [ClipBridge-Text.exe](ClipBridge-Text.exe)。
- iPhone 导入[剪桥临传精简版](剪桥临传精简版.shortcut)。
- 常驻服务端使用 [ClipBridge-Resident-Server.tar.gz](ClipBridge-Resident-Server.tar.gz)。

以上链接在解压后的项目内可用。根目录的 ClipBridge-Text.zip 包含原版快捷指令。archive/ 保存旧包、诊断包和计时实验。windows-app/ 存放 Windows 源码，shortcuts/ 存放快捷指令构建工具。

## 本地恢复

在备份目录中打开 PowerShell，恢复到新目录。

    git clone ClipBridge-v1.0.0.bundle ClipBridge-restored
    git -C ClipBridge-restored switch -c restore-v1 v1.0.0

需要整理前的文件布局时，在新副本运行以下命令。

    git -C ClipBridge-restored switch -c original v1.0.0~1

无 Git 时可解压 ClipBridge-v1.0.0.zip 获取整理后的项目。可用 Get-FileHash 核对 SHA256SUMS。

备份不含设备授权、配对状态、证书、服务器系统配置和本地运维目录。原配对失效时需重新配对。不要用程序包覆盖线上数据。
