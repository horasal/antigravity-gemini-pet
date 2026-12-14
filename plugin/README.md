# 哈基米反重力桌宠插件（gemini-chan）

纯 Rust 轻量 Antigravity 桌面宠物插件，内置多角色 `.zip` 角色包与配套主题皮肤（开箱内置**哈基米**与**雾宁《白银之城》**）。

## 功能特性

- **零黑框实时会话联动**：默认关闭 Windows 命令行 Hook（`hooks.json` 内 `enabled: false`）以杜绝黑框闪烁，通过只读监听本地活跃会话 `transcript.jsonl` 实时感知模型、思考强度、工具调用与步骤进度。
- **窗口顶边蹲坐与物理互动**：支持拖拽并蹲坐在桌面窗口顶边、桌面角落小憩、摸摸头触发爱心、晃动窗口震惊掉落以及一键「待在原地」模式。
- **CTX / 配额双环状态仪**：实时显示上下文占用与缓存命中率，并低频只读调用官方 `agy usage --json`（未安装或未登录时优雅降级）。
- **单文件 `.zip` 角色包切换**：托盘右键即刻切换角色、对话人设与整套 HUD / 气泡主题皮肤，并支持 `.toml` 台词热重载。

## 快速运行

双击 `gemini-chan.exe`，或从终端启动：

```powershell
.\gemini-chan.exe daemon
```

## 安装为 Antigravity 本地插件（可选）

```powershell
.\gemini-chan.exe install-plugin
```

该命令会将插件声明与桌面宠打包复制到 `%USERPROFILE%\.gemini\config\plugins\gemini-chan\`。
