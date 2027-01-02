<div align="center">

# Stellaris Launcher

**小巧、原生的 Windows《群星》启动器 —— 播放集、模组、DLC、冲突检测与 DLL 插件一站管理。**

> **告别 Electron 启动器，直接启动 `stellaris.exe`。**

[![English](https://img.shields.io/badge/lang-English-blue.svg)](README.md)
[![简体中文](https://img.shields.io/badge/lang-%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-red.svg)](README.zh-CN.md)
[![release](https://img.shields.io/github/v/release/Yidhar/stellaris-launcher?style=flat&color=08C)](https://github.com/Yidhar/stellaris-launcher/releases)
[![platform](https://img.shields.io/badge/platform-Windows%20x64-0078D6?style=flat)](https://github.com/Yidhar/stellaris-launcher/releases)
[![license](https://img.shields.io/github/license/Yidhar/stellaris-launcher?style=flat&color=08C)](LICENSE)
[![GitHub stars](https://img.shields.io/github/stars/Yidhar/stellaris-launcher?style=flat&label=%E2%98%85&color=08C)](https://github.com/Yidhar/stellaris-launcher)

</div>

## 概览

Stellaris Launcher 面向 Windows 平台（Stellaris 4.5，x64），用于替代官方 Paradox 启动器日常游玩。程序使用 Rust 编写，体积仅数 MB，无需启动 Electron 即可管理播放集、模组、DLC 与原生 DLL 插件，并按游戏期望的工作目录、`SteamAppId` 和参数直接拉起 `stellaris.exe`。

| 页面 / 能力 | 说明 |
| --- | --- |
| **游玩**（`stellaris-launcher.exe`） | 以游戏原画为背景的毛玻璃界面：切换播放集、**开始游戏** / **继续存档**，以及官方启动器的公开新闻卡片 |
| **播放集** | 支持排序的模组列表、导入/导出官方分享 JSON、只读导入官方启动器数据库、按播放集开关 DLC（`disabled_dlcs`）与 DLL 插件 |
| **模组与创意工坊** | 模组库浏览、铁人成就校验和检查、本地模组脚手架、上传前预检，以及通过本地 Steam 客户端上传至创意工坊 |
| **DLL 插件** | 基于 `stl-plugin.json` 的一等插件支持、带 SHA-256 校验的插件索引（`plugins.jsonl`）、构建时间戳兼容性检查、配置同步、游戏内加载提示（`stl_notice.dll`）与外部注入 |
| **冲突检测与排序** | 检测缺失模组/依赖、过期整文件覆盖、BOM 改名与重复定义、补丁加载顺序错误，并给出最小排序修复方案 |
| **设置与诊断** | 9 种界面语言、画面设置编辑、路径脱敏后的可选崩溃报告、后台自动更新，以及完整的命令行工具（`stl.exe`） |

## 安装

从 [GitHub Releases](https://github.com/Yidhar/stellaris-launcher/releases) 下载最新版本：

| 安装包 | 行为 |
| --- | --- |
| **`stellaris-launcher-setup-v….exe`** | 仅当前用户安装（无需管理员权限）至 `%LOCALAPPDATA%\Programs\Stellaris Launcher`，创建开始菜单快捷方式（可选桌面图标），并在「应用和功能」提供卸载器（卸载时询问是否保留数据） |
| **`stellaris-launcher-v….zip`** | 便携版：解压即用 `stellaris-launcher.exe` 或 `stl.exe`。首次启动会注册到「应用和功能」与 Win+R `stellaris-launcher`；卸载（`--uninstall`）仅清理压缩包自带文件 |

启动器数据（播放集、设置、日志、更新暂存）位于 `%APPDATA%\stellaris-launcher`；已安装的 DLL 插件位于 `Documents\Paradox Interactive\Stellaris\plugins\<id>\`。

> **提示：** 启动游戏或上传创意工坊前需保持 Steam 运行。本启动器不实现 Paradox 账号登录，需要 Paradox 会话令牌的联机功能请继续使用官方启动器。

## 命令行速查

`stl.exe` 提供与图形界面一致的核心命令（完整参数见 `stl --help`）：

```text
stl status                                  查看游戏构建、当前播放集与插件状态
stl import-official                         复制 Paradox 启动器播放集（数据库只读）
stl playsets                                列出全部播放集
stl playset show|new|use|remove|rename|...  管理播放集、导入导出分享 JSON、编辑模组
stl mods [--all] [--ironman]                列出可用模组与铁人模式兼容性
stl mod new <name> [--tags a,b]             新建本地模组（目录与描述文件）
stl mod upload <mod> [--yes]                预检并上传模组至 Steam 创意工坊
stl dlc [enable|disable <name>…]            查看或开关当前播放集的 DLC
stl check [--playset X] [--mod Y]           检查模组问题与文件/定义覆盖关系
stl sort [--playset X] [--apply]            计算（并可选应用）合理加载顺序
stl plugins / stl plugin install|enable|... 管理 DLL 插件与插件索引
stl launch [--continue] [--playset X]       写入 dlc_load.json、启动游戏并注入插件
stl stop                                    关闭运行中的游戏
stl news [--refresh]                        获取官方启动器公开新闻源
stl crash [folder] [--out dir]              在本地查看崩溃目录与待发送报告
stl open <stl://…> [--yes]                  处理 stellarismod.com 链接（先确认）
stl import --url <export> | --data <…>      从 stellarismod.com 导入播放集
stl login [--code …] / logout / account     登录 stellarismod.com（不接触密码）
stl wiki-entry <mod>                        为已发布工坊模组创建站点词条
stl self-update [--check]                   从签名镜像或 GitHub Releases 更新
```

## stellarismod.com 与自动更新

- **`stellarismod.com` 集成**：站点按钮会通过 `stl://` 链接唤起启动器（由 `relay` 交接给已打开的窗口），用于导入播放集、添加工坊模组、安装托管插件、添加插件索引或授权登录。所有操作执行前都会弹窗确认，下载文件均核对 SHA-256。详见 [docs/SITE.md](docs/SITE.md)。
- **自动更新**：启动时（及运行期间每 6 小时）优先查询经 Ed25519 签名的镜像清单（`dl-cn.stellarismod.com` / `dl.stellarismod.com`），失败时回退至 GitHub Releases。更新包在后台下载并校验 SHA-256，重启时将旧文件重命名为 `.old` 后替换（失败自动回滚）。可在「设置 → 启动器更新」中关闭。

## 文档索引

| 文档 | 说明 |
| --- | --- |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 仓库结构、crate 与模块边界、数据目录与跨模块不变量 |
| [docs/DESIGN.md](docs/DESIGN.md) | 核心设计决策、取舍理由与早期路线图 |
| [docs/PLUGINS.md](docs/PLUGINS.md) | DLL 插件清单规范速查（schema v2） |
| [docs/PLUGIN_HANDBOOK.zh-CN.md](docs/PLUGIN_HANDBOOK.zh-CN.md) | DLL 插件完整开发手册（[English](docs/PLUGIN_HANDBOOK.md)） |
| [docs/CONFLICTS.md](docs/CONFLICTS.md) | 冲突检测规则、实测覆盖行为与排序算法 |
| [docs/SITE.md](docs/SITE.md) | `stellarismod.com` 集成协议（`stl://`、授权、下载、词条） |
| [docs/FINDINGS.md](docs/FINDINGS.md) | Paradox 官方启动器逆向调研记录 |
| [docs/PROBLEMS.md](docs/PROBLEMS.md) | 官方启动器已知问题与实现踩坑记录 |
| [CONTRIBUTING.md](CONTRIBUTING.md) | 问题反馈、PR 流程、构建测试命令与文档分层约定 |

## 从源码构建

需要稳定版 Rust 与 Windows x64 工具链。CI 运行在 `windows-2022`（见 [.github/workflows/build-release.yml](.github/workflows/build-release.yml)）：

```powershell
cargo test --workspace --locked
cargo build --release --locked
```

构建产物位于 `target\release\`：`stellaris-launcher.exe`、`stl.exe`、`stl_notice.dll`。打包便携压缩包与 Inno Setup 安装包：

```powershell
pwsh scripts/package_release.ps1 -Version vX.Y.Z
pwsh scripts/package_installer.ps1 -Version vX.Y.Z
```

`.cargo/config.toml` 关闭了 HTTP/2 多路复用，避免部分网络环境下连接 crates.io 超时。开发辅助脚本位于 `tools/`（`asar_extract.py`、`make_icon.py`、`shot_gui.py`）。

## 许可

基于 [MIT License](LICENSE) 开源。本仓库不包含任何 Paradox Interactive 的专有文件。

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=Yidhar/stellaris-launcher&type=Date)](https://star-history.com/#Yidhar/stellaris-launcher&Date)
