# 通用 iPhone 快捷指令 1.0

普通用户使用维护者签名的「剪桥临传 1.0」和「剪桥历史 1.0」，导入时分别选择自己扫码得到的新版 iphone.access。参见[自部署指南](../SELFHOST.md)和[工作流说明](v11.md)。

维护者在项目根目录使用 Cherri 3.0.0 构建两份动态地址模板。放置编译器到 .pilot-ops/shortcuts/cherri 后运行以下命令。

```sh
python3 shortcuts/build.py --v11
python3 shortcuts/build.py --history
python3 shortcuts/test_access.py
python3 shortcuts/test_v11_workflow.py
python3 shortcuts/test_history_workflow.py
```

保留 --v11 构建选项和源文件名，当前输出是 1.0。未签名模板位于 shortcuts/dist。按[自部署指南](../SELFHOST.md)使用 GitHub Actions 的 Shortcuty 工作流签名。也可在 Mac 上运行 `bash shortcuts/sign.sh`。签名后在 iPhone 上检查导入、授权、交换和历史。不要分发个人配置。旧版 text 和 lite 仅用于原开发仓库的兼容测试。
