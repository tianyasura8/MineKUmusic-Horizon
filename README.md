# MineKUmusic for Horizon (Rust Minecraft 26.3)

将开源模组 **[MineKUmusic](https://github.com/kuxiaole/MineKUmusic)**（上游 `1.9.6`（commit `e364a9c`，2026-12-26））高保真移植到 **Horizon（Rust 版 Minecraft）26.3** 的**原生模组**（`.hmod`）。

> **重要平台说明**：本仓库是 **Horizon 原生模组**，不是 Java 版 Fabric / NeoForge 模组，不能放进普通 Java 版 `.minecraft/mods`。目标运行环境是 Horizon 的 Minecraft `26.3`（协议号 `777`）。

- 模组 ID：`minekumusic`
- 许可证：`GPL-3.0-only`（与上游 MineKUmusic / DangoMusic 一致，见 `LICENSE` / `NOTICE` / `CREDITS.md`）
- 目标 Horizon pin（SDK 签名锁定）：
  - `game = "26.3"`
  - `horizon = "c666da0ce8ba97d5542e9d321d40f9df10455e29"`
  - `mixins = "4b21053b491513f3991272cca1898e39889de06c"`
  - 工具链：由 pin 决定（当前对应 Rust `1.99.1`，无需仓库内放 `rust-toolchain.toml`）

## 当前进度（透明说明）

按严格的四阶段确认流程推进，每阶段完成后停下确认：

- **阶段一（已完成并确认）**：全源码盘点、技术栈映射、音频与网络方案选型确认。
  - 上游主要是 **Kotlin**（非测试约 3.8 万行）而非 Java；4 个注册进 `ModuleManager` 的核心模块为 `NeteaseMusic`、`Lyrics`、`DynamicIsland`、`SongCard`（共 85 个 `@ModuleValue` 配置项）。
- **阶段二（当前骨架）**：可编译、可加载的模组骨架与基础设施。当前包含：
  - 官方 `#[mod_api::horizon_mod]` 入口、Controls 自定义按键绑定（默认 `M`，可在游戏内改键）；
  - `dangomusic:channel` 与 `dangomusic:party` 通过 `play_raw` 声明原始通道（不强制对端装 Horizon 模组），有界入站字节队列；
  - 固定大小后台工作线程池（`try_send` 非阻塞投递、队列满立即返回、取消令牌、panic 隔离、`Drop` 绝不 `join` 阻塞主线程）；
  - 主线程非阻塞 `Inbox`（每 tick 最多消费 256 条）；
  - 与上游字节结构兼容的 `config/dangomusic/config.json` 读写：85 项配置元数据（`Int` clamp / `Float` 拒绝 NaN + ties-to-even 舍入 / `Color` `#RRGGBB` 大写规范化）、损坏文件自动回退默认、`.tmp` 原子重命名、文本未变化跳过写盘、第 3 tick 恢复模块开关、40 tick 周期保存检查 + 脏状态防抖写盘 + 退出后台落盘；
  - 可交互的阶段二测试面板：点击行即可开关 `NeteaseMusic` / `Lyrics` / `DynamicIsland` / `SongCard` 模块并自动后台保存（带滑块插值与悬停动画），展示后台任务、通道缓存与配置状态。
  - **注意**：阶段二的测试面板**不是最终音乐点歌 UI**；音频解码（Symphonia + cpal）、网易云/QQ/酷狗 API、歌词/灵动岛/3D 世界歌词特效与完整 `MusicScreen` 动画在阶段三逐模块完整接入。
- **阶段三 / 阶段四**：待本阶段确认后逐模块实现并联调审计。

## Differences from the original / 与原版的差异

逐项行为编号与证据见 [`PORT.md`](PORT.md)。当前 `main` 分支为**阶段二骨架 + 阶段三 M1（数据模型与歌词引擎）+ M2（三音源在线 API、账号与扫码登录、歌词在线拉取）**，尚未接入流式播放引擎与正式界面：

- **B1–B6（`coded`）**：入口按键、`dangomusic:channel`/`party` 通道声明、非阻塞工作线程池、85 项配置读写与清洗、模块开关状态机均有单元测试覆盖，但尚未在 Horizon 真机运行中逐项验证（因此按官方口径标为 `coded` 而非 `done`）。
- **B7（`adapted`）**：按 `M` 打开的当前界面是用于验证配置/渲染管线的临时开关面板，**不是**原版的音乐点歌主界面（完整界面为 B15）。
- **B8（`coded`，M1）**：跨音源 `Track`（含网易云云盘 `simpleSong` 兼容）、歌单/歌手模型、三档音质降档链、`stable_id`/`hash33`、队列状态机（`insertNext`/`enqueue`/`growQueue`）、派对曲目安全编解码、配置运行时热同步快照与歌单加载进度作用域已实现并有单元测试。
- **B14 解析部分（`coded`，M1）**：LRC / YRC（含 10 秒×3 句漂移修复与 1.5 秒窗口翻译对齐）/ KRC（XOR+zlib+`type=1` 翻译）/ QRC（上游非标准 DES 表+zlib+XML 反转义）解析、中日韩分行 `LyricSplit`、逐字时间轴与二分当前行定位已完成。**歌词在线拉取编排归 M2 音源 API，歌词上屏渲染与偏移归 M5 UI。**
- **B9–B11 与 B21（`coded`，M2）**：网易云（weapi/eapi 加密、搜索三级回退、直链音质链、歌词与云歌词、扫码轮询）、QQ 音乐（搜索、直链白名单与试听剔除、QRC 歌词、续期换票、每日30首/云盘/歌单/歌手、基于 TLS WebSocket 的 MQTT5 扫码通道）、酷狗（网关/网页签名、多链直链与 Symphonia 可解码性探测、KRC 歌词、个人歌单倒序分页与 sort 排序、概念版每日 VIP、云盘加解密、普通/概念版扫码）以及 RFC 6265 CookieJar、加密账号持久化与 `SourceService` 非阻塞任务管道已实现并有 96 项单元测试。所有网络与落盘操作均在后台线程执行，主线程仅消费事件缓存，且用单调 `request_id` 过滤过期响应。**尚未对真实在线服务器做真机联调（故标 `coded` 非 `done`）。**
- **其余（B12–B13、B15–B20 `todo`）**：音频流式解码播放与均衡器 DSP、全服点歌逻辑、一起听网络同步、完整 `MusicScreen` 页面与动画、HUD/灵动岛/3D 歌词上屏、生物摇摆、SMTC 与多语言将在后续模块补齐。
- **已知平台差异（提前说明）**：
  - 音频输出使用独立 `cpal` 流（不进入游戏 OpenAL 空间声道），因此音乐不随玩家转身改变声像；均衡器与混响在模组 DSP 链内完成。
  - 不加载自定义 GLSL 着色器：毛玻璃背景用 SDK `apply_screen_blur` / CPU Stack Blur 近似；`mod_image` 单图集槽在非世界或超预算场景下降级为封面主色渐变。
  - 原生 `.hmod` 是源码包，由官方启动器在本机按精确 SDK pin 编译进游戏，不随 Java 版 JAR 直接放入 `mods/`。

## 安装方式（Horizon）

### 方式 A：从 GitHub Release 一键直装（推荐）

从 GitHub Release 用 Horizon 官方启动器一键安装（当前阶段二骨架预发布标签为 `v0.1.0-stage2`）：

```bash
horizon-launcher mods add-github https://github.com/tianyasura8/MineKUmusic-Horizon/releases/tag/v0.1.0-stage2 --trust-native-code
# 后续更新：
horizon-launcher mods update-github minekumusic
```

也可以手动下载 Release 中的 `minekumusic-0.1.0.hmod` 放进游戏实例目录的 `horizon-native-mods/` 文件夹（**注意是 `horizon-native-mods/`**，旁边是内容/WASM 模组用的 `horizon-mods/`）。

> **原生模组运行方式（官方源码确认）**：Horizon 的原生 `.hmod` 是**源码包**（含 `horizon-mod.toml`、`Cargo.toml`、`Cargo.lock`、`src/`），游戏启动时不会直接动态加载它，而是由官方启动器针对你本机精确锁定的游戏构建（pin）在本地编译并组合进游戏。因此手动放入 `.hmod` 后，需要在启动器的 **Settings > Native mods**（或在 Mods 页选中后）触发原生构建，再启动对应构建实例。推荐直接用上面的 `mods add-github` 或启动器界面一键安装。

### 方式 B：从源码构建（需要官方 `cargo-horizon-mod` 工具）

```bash
# 1. 安装官方 cargo-horizon-mod（见 Horizon 官方文档 docs/modding/src/how-to/content-mods.md）
# 2. 克隆仓库并构建（首次会自动下载并做 minisign 验签 + SHA-256 校验目标 Horizon pin 的 SDK 到 .horizon/sdk）
cargo horizon-mod build
# 产物位于：target/horizon-mod/minekumusic.hmod

# 3. 使用官方检查器校验包体与游戏内 surface
cargo horizon-mod check target/horizon-mod/minekumusic.hmod
```

本地纯 Rust 逻辑测试（不启动游戏）：

```bash
cargo +1.99.1 test --lib -j 2
```

> 注意：本地直接 `cargo test` 会把 SDK 传递依赖并入 `Cargo.lock`；正式提交前使用官方 `horizon-launcher native-lock . --update-lock` 重新生成只含模组 registry 依赖的干净 `Cargo.lock`。本仓库遵循 Horizon 硬规则：**不含 `[features]` 表、不含 `build.rs`、不含 `build-dependencies`、无 `git` 依赖源**，提交 `Cargo.lock` 并打入 `.hmod`。

## 配置与存档兼容

- 配置文件路径：`<游戏实例目录>/config/dangomusic/config.json`（与 Java 版 MineKUmusic / DangoMusic 完全一致）。
- 你可以直接把 Java 版已有的 `config/dangomusic/config.json` 复制到 Horizon 实例对应路径：同名模块的开关和 `values` 会按上游规则自动读取，非法字段只会跳过并保留默认。

## 发布渠道说明

1. **Horizon 官方模组商店（`playhorizon.dev/mods` 与启动器 Mods 页）**：通过向 [`horizon-rust/horizon-mods`](https://github.com/horizon-rust/horizon-mods) 提 PR 上架（条目 `mods/minekumusic.toml` 指向本仓库 GitHub Release 上的 `.hmod` 下载直链与 SHA-256）。官方允许 GPL 协议，但要求**原创图标**、完整描述功能与非目标，并在 CI 与人工 review 中审查。为避免上架一个“空壳骨架”误导玩家，计划在完整功能移植并审计完成后提商店 PR（草稿与字段已准备，条目格式对齐官方 `kind = "native-mod"`）。
2. **GitHub Release 直装（立即可用）**：不依赖商店人工审核，完整 `.hmod` 挂上 Release 后玩家即可用上面的 `add-github` 一键安装与更新。
3. **MC百科（`mcmod.cn`）**：需要作者本人账号登录网页提交词条并等待人工审核（无开放写入 API；下载区上传文件仅限编辑员/授权用户）。百科的“支持 MC 版本”面向 Java 版版本号，投稿文案中必须明确写明“Horizon Rust 引擎原生模组，非 Java 版 Mod”。
4. **Modrinth**：截至查询时 Modrinth API `tag/loader` 列表没有 `horizon` loader，不支持直接以 `.hmod` 上架。

## 署名与致谢

- **MineKUmusic** — kuxiaole（小乐）及贡献者（<https://github.com/kuxiaole/MineKUmusic>），GPL-3.0
- **DangoMusic** — Sorihiko（MineKUmusic 的上游项目），GPL-3.0
- **AllMusic** — Coloryr（服务端协议与全服点歌机制参考）

详见 `CREDITS.md`。
