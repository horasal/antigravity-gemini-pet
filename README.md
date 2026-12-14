# 哈基米反重力桌宠（Antigravity Desktop Pet）

**简体中文** | [English](README_EN.md)

一款专为 **Antigravity** 打造的超轻量 Windows 桌面陪伴应用。它会常驻在你屏幕边缘或常用窗口顶边，一边陪你写代码、排查报错、盯着上下文与额度变化，一边根据你当前的工作状态给出鲜活的性格吐槽与表情动作。

开箱内置两套风格迥异、附带专属 UI 皮肤与角色台词的 `.zip` 角色包：
- **哈基米**：活泼粘人的炫彩异瞳猫娘，搭配深空星辉主题面板。
- **雾宁（游戏《白银之城》）**：沉稳冷静的维多利亚侦探，搭配羊皮纸与黄铜仪表主题皮肤。

---

## 视觉效果预览

<p align="center">
  <img src="docs/demo.gif" alt="哈基米反重力桌宠实机动态演示" width="75%" /><br/>
  <sub><b>实机动态演示</b>：Live2D 部件呼吸摇曳、拖拽互动与双环状态仪实时显示</sub>
</p>

<p align="center">
  <img src="docs/title.png" alt="哈基米反重力桌宠多种姿态与双环状态仪展示" width="90%" /><br/>
  <sub><b>多姿态与双环状态仪</b>：展示开心问候、手持放大镜专注检查、日常陪伴与蜷缩睡眠等丰富形态</sub>
</p>

<p align="center">
  <img src="docs/screenshot1.png" alt="Antigravity 任务步骤实时联动气泡与双环 HUD" width="90%" /><br/>
  <sub><b>Antigravity 实时工作联动</b>：同步感知当前任务清单进度与上下文 / 5h 配额消耗，并以角色口吻给出吐槽气泡</sub>
</p>

---

## 核心功能一览

- **灵动桌面互动**：
  - 支持拖到编辑器或浏览器窗口顶边自动吸附蹲坐（可坐姿晃腿，或惬意趴在窗沿上）。
  - 鼠标轻抚头顶触发害羞/爱心特效；快速左右晃动窗口时角色会慌张抓紧或受惊掉落。
  - 在工作期间或长时间闲置时会自动自娱自乐，随机与窗口互动，也能随时一键开启「待在原地」防止乱跑。
- **Antigravity状态仪**：
  - 悬浮卡片实时呈现当前会话使用的模型名、思考强度（如「极高」）、上下文占用与缓存命中率，以及 5 小时配额倒计时与每周剩余额度。
  - 状态面板可根据角色包自动切换整套边框、配色与状态徽章。
- **零 Token 消耗的台词系统**：
  - 完全在本地触发，句式变化丰富，会结合你当前的项目名称、工具报错、步骤进度或剩余额度自然接话，不重复车轱辘话。
- **单文件 `.zip` 角色包热切换与中英双语切换**：
  - 每个角色就是一个独立的 `.zip` 压缩包（含立绘部件、12 种表情、多姿态、小道具、专属台词和 UI 皮肤），放到 `assets/packs/` 目录后即可在托盘右键菜单一键秒切；支持自动跟随系统语言或通过托盘菜单 `语言 / Language` 实时切换中文 / English。

---

## 下载与快速上手

### 1. 下载并运行（Windows 10 / 11）

1. 前往本仓库右侧的 **[Releases](https://github.com/horasal/antigravity-gemini-pet/releases)** 页面，下载最新的 **`gemini-chan-windows-x86_64.zip`**。
2. 将压缩包完整解压到任意本地目录（保持 `gemini-chan.exe` 与同级的 `assets/` 目录在一起）。
3. 双击 **`gemini-chan.exe`** 即可启动桌宠，右下角系统托盘也会同步出现图标。

### 2. 日常操作速查

| 操作 | 效果 |
| --- | --- |
| **左键单击宠物** | 弹出 4 键快捷菜单：**待在原地 / 漫游**、**唤起 Antigravity 窗口**、**显示 / 隐藏状态仪**、**小憩 / 唤醒** |
| **按住拖动宠物** | 自由移动位置；拖近常见桌面窗口的顶部边框时松手，即可坐上窗口顶边 |
| **在头顶来回轻抚** | 触发摸摸头互动与爱心粒子，连续轻抚还有连击彩蛋台词 |
| **右键托盘图标** | 一键切换不同 `.zip` 角色包、开关「始终置顶」「窗口蹲坐」「跟随活跃窗口」、热重载词库或退出 |

### 3. 添加或分享更多角色包

1. 从 **[Releases](https://github.com/horasal/antigravity-gemini-pet/releases)** 或社区获取单独的 `xxx.zip` 角色包。
2. 直接把 `.zip` 文件放进解压目录下的 `assets/packs/` 文件夹。
3. 右键系统托盘图标 -> 在「切换角色包」子菜单中选择新角色即可立即生效。

### 4. 可选：安装为 Antigravity 本地插件目录

如果你想把整套桌宠、资源与插件声明一并整理到 Antigravity 的标准插件目录（`%USERPROFILE%\.gemini\config\plugins\gemini-chan`），可在终端运行：

```powershell
.\gemini-chan.exe install-plugin
```

---

## 安全与 Antigravity 服务条款（ToS）合规说明

本项目在设计上严守反重力的ToS：

- **只读本地数据 + 官方公开 CLI**：上下文占用、模型名与工作状态完全通过只读观察本地活跃会话记录获取；配额数据仅低频调用官方已登录的 `agy usage --json` 命令（当环境未安装或未登录 `agy` 时自动降级，不影响桌宠运行）。
- **零云端 Token 消耗**：所有气泡对话、吐槽组合与动画状态均在本地瞬间完成，不会向任何模型发送额外请求，也不会向对话中注入任何隐藏系统提示词。
- **不碰凭证、不改客户端、不联网**：不读取或解密登录 Token / Cookie，不拦截或修改客户端请求与二进制文件，程序本身不发起任何外部网络请求。

> 注：本工具为开源桌面陪伴项目，内置的社区二创角色包仅用于个人桌面美化与学习交流，与相关游戏及平台官方无从属关系。

---

## 使用 Antigravity 制作你自己的专属桌宠

不需要自己写代码，也不需要手动抠图调坐标——本仓库已经为你准备好了一套完整的 **Antigravity 制作技能包**。导入后，只需要在 Antigravity 里丢给它一张角色参考图，它就能自动调度 **Nano Banana** 画图、切图、对齐、写角色性格台词并打包成可直接使用的 `.zip` 角色包。

### 第一步：导入桌宠制作技能

将本仓库中的 [`docs/skills/gemini-chan-pet-maker`](docs/skills/gemini-chan-pet-maker/SKILL.md) 整个文件夹复制到你的 Antigravity 技能目录：

- **全局生效（推荐）**：复制到 `%USERPROFILE%\.gemini\config\skills\gemini-chan-pet-maker`
- **或当前项目生效**：复制到工作区 `.agents\skills\gemini-chan-pet-maker`

### 第二步：在 Antigravity 对话中发起制作

打开 Antigravity 新对话，发送角色立绘参考图（或直接描述想要的角色外形、服装、性格与口癖），例如：

> “请帮我用桌宠制作技能，参考这张图片制作一个新的桌面宠物角色包：角色叫【xxx】，性格偏【高冷/元气/傲娇……】，顺便配一套对应风格的 UI 边框。”

### 第三步：确认 Q 版设定稿，等待全自动生成

1. **造型把关**：Antigravity 会先调用 **Nano Banana** 生成一张标准 Q 版比例设定图发给你确认，确保头身比、服装特征与画风让你满意。
2. **全自动生成与打包**：确认后，它会自动分批绘制分体部件、12 种统一基线的表情、4 种全身姿态、工作小道具与主题 UI 边框，并自动去绿幕、检测拼装预览图、按角色人设撰写整套台词、通过内置自检并导出一个 `<你的角色ID>.zip`。
3. **导入开玩**：把生成的 `.zip` 放进 `assets/packs/`，右键系统托盘切换角色，新的桌宠就立刻出现在你的桌面上啦！

---

## 开源协议与相关项目

- 本项目代码采用 **[MIT License](LICENSE)** 开源。
- 内置字体 **Maple Mono CN** 遵循 **SIL Open Font License 1.1**（详情见 [assets/fonts/LICENSE.txt](assets/fonts/LICENSE.txt)）。
- 本项目的初始灵感来源于 [OrangeOrcaDraws/gemini-chan-antigravity-pet](https://github.com/OrangeOrcaDraws/gemini-chan-antigravity-pet)。
