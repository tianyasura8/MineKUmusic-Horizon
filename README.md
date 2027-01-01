# MineKUmusic-rs 1.0.0 (Full Edition) — Horizon 26.3 PC 原生模组

基于 `MineKUmusic-Sunrise-26.3-Full.zip` 移植适配到 **PC Horizon 26.3**（pin `c666da0ce8ba97d5542e9d321d40f9df10455e29`，mixins `4b21053b491513f3991272cca1898e39889de06c`）的原生客户端音乐模组。

- **协议通道**：`dangomusic:channel`（21 字节大端分帧，magic `0x44474D53`），与 Java 服务端插件 **MineKUmusic / DangoMusic 1.9.6** 字节级兼容。
- **推荐服务端搭配**：`MineKUmusic-server-1.9.6.jar`（支持 Paper / Leaf / Folia 26.x，需 Java 25 服务端；已带 Rust 客户端双端兼容握手）。不兼容旧的 `MineKUStream-1.0.0.jar`（`minekustream:stream` 协议）。
- **入口与操作**：
  - 按 **`M`** 键（可在按键设置中搜索“打开 MineKUmusic 音乐播放器”改键）打开/关闭播放器。
  - 或在**聊天框输入 `music`（或 `/music`、中文 `音乐`）发送**，开关界面（消息不会发出）。
- **Full 版特性**：个人三音源曲库（网易云 / QQ / 酷狗）、扫码登录（二维码点阵绘制）、10 段 EQ / 倍速变调 / 声学 DSP、逐字歌词弹簧动画与翻译、全服点歌与投票/付费确认状态机、液态玻璃 UI 与 5 种 HUD/世界内歌词挂件。
- **依赖说明**：音频解码使用 symphonia；HTTP 使用 `ureq` 的 `native-tls`（Windows 上走系统 SChannel `schannel`），**不引入 `ring` / `aws-lc-sys` 原生链接库**，避免 Windows 原生构建出现 second provider 冲突。

## 安装与编译（Windows PC Horizon）

PC Horizon 原生模组为源码包（`.hmod`），由启动器在本机调用 `native-build` 编译链接到预编译游戏。

**方式 A：一键脚本（推荐，自动修复 MinGW 链接库缺失）**
1. 右键用 PowerShell 运行 `MineKUmusic-PC-Build-Install.ps1`（若提示执行策略限制，用 `powershell -ExecutionPolicy Bypass -File .\MineKUmusic-PC-Build-Install.ps1`）。
2. 脚本会自动补全 `libimm32.a` / `libversion.a` / `libdinput8.a`，备份旧 `minekumusic*.hmod`，安装 1.0.0 包并调用 `horizon-launcher.exe native-build --trust-native-code`。
3. 构建成功后回到启动器点「开始游戏」，进服按 `M` 即可打开播放器。

**方式 B：手动导入**
1. 在 Horizon Launcher 模组页导入 `minekumusic-1.0.0.hmod`（或放入实例目录 `horizon-native-mods/` 并在 `horizon-mods.txt` 中启用 `mod.minekumusic:true`）。
2. 点击模组页的 Build（或运行 `horizon-launcher native-build --trust-native-code`）。

## 开源许可与致谢
- 本移植：tianyasura8，GPL-3.0-only。
- 上游：[MineKUmusic](https://github.com/kuxiaole/MineKUmusic) v1.9.6（作者 **kuxiaole / 小乐**）、Sorihiko 的 DangoMusic、Coloryr 的 AllMusic（均 GPL-3.0）。上游作者未参与、未背书本移植。
