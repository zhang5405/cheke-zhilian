# 车客智联 · Cheke Zhilian

> 二手车销售的存量客户唤醒工具：把微信聊天记录变成客户画像，把车源匹配给对的人，把「不知道聊什么」变成一条能发出去的消息。

[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-lightgrey)
![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB)
![Rust](https://img.shields.io/badge/Rust-stable-dea584)
![React](https://img.shields.io/badge/React-19-61DAFB)
![Python](https://img.shields.io/badge/Python-3.10-3776AB)

**English**: A local-first Windows desktop app for used-car sales. It imports a salesperson's own WeChat chat history, uses an LLM (any OpenAI-compatible endpoint or a local model) to extract customer intent, budget and constraints with quotable evidence, matches vehicles to customers and vice versa, and drafts follow-up messages. All customer data stays on the machine, encrypted with SQLCipher.

---

## 这是什么

一个 Windows 桌面程序（Tauri 2 + Rust 后端 + React 界面），以及一个随程序调用的微信记录导入引擎（Python）。

销售在自己电脑上登录着微信，程序读取本机聊天记录，由大模型分析每位客户的意向、预算、在意的点，再拿手里的车源配人、配车，并替销售写好跟进话术。客户数据全程在本机加密保存，不经过任何中间服务器；大模型由使用者自己配置。

它的位置很窄：ERP 管车管单，企业微信 SCRM 做通用私域，这个项目只做「理解客户、唤醒客户」这一件事。

## 界面

<p align="center"><img src="docs/images/poster.jpg" width="360" alt="产品概览"></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/workbench.jpg" width="100%" alt="工作台"><br><sub><b>工作台</b> · 今天该跟谁，每人配一台车，一键写话术</sub></td>
    <td align="center" width="50%"><img src="docs/images/customers.jpg" width="100%" alt="客户库"><br><sub><b>客户库</b> · 五层标签与画像摘要，按意向、断联天数筛选</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/vehicles.jpg" width="100%" alt="车源"><br><sub><b>车源</b> · 一句话录入、表格导入、粘贴识别，每台车 13 项信息</sub></td>
    <td align="center"><img src="docs/images/vehicles-paste.jpg" width="100%" alt="粘贴一段话识别车源"><br><sub><b>粘贴一段话</b> · 模型抽出多台车，勾选后入库</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/match-by-vehicle.jpg" width="100%" alt="匹配中心"><br><sub><b>匹配中心</b> · 人找车 / 车找人，每条加减分都引客户原话</sub></td>
    <td align="center"><img src="docs/images/scripts.jpg" width="100%" alt="话术"><br><sub><b>话术</b> · 6 场景 × 3 语气，一次三版，可改可收藏</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/customers-import.jpg" width="100%" alt="导入微信"><br><sub><b>导入微信</b> · 扫描本机微信只建索引，不读出聊天内容</sub></td>
    <td align="center"><img src="docs/images/settings.jpg" width="100%" alt="设置"><br><sub><b>设置</b> · 多套模型配置，四类任务分别指定</sub></td>
  </tr>
</table>

> 截图用虚构数据跑出，人名已做遮罩。

## 功能

| 模块 | 能做什么 |
|---|---|
| 导入微信记录 | 扫描本机微信，出联系人清单（单聊/群聊、消息数、语音数、首末次聊天、断联天数、最近一句话），可按关键词、断联天数、消息数筛选，三种预设一键选人；重复导入只补新增；导完立即删除引擎产生的明文文件 |
| 语音转文字 | 微信语音直接解成文字写回消息；可选用本机模型（sherpa-onnx，首次下载约 239 MB，之后离线）或云端转写接口 |
| 客户分析 | 五层标签（意向、需求、心理、行为、基础）+ 画像；每条标签带原话证据，点击跳到对应聊天；批量分析支持限流重试、断点续跑、耗时预估 |
| 车源 | 一句话录入（「19年卡罗拉 1.2T 白 6万公里 7.5万」）、Excel/CSV 表格导入（表头自动映射、记住模板、支持 GBK）、粘贴文本让模型抽取；每台车 13 项字段 |
| 匹配中心 | 人找车 / 车找人，带加权评分与引用客户原话的加减分理由；可选向量语义层；已明确说不买的客户不再打扰 |
| 话术 | 6 个场景 × 3 种语气，一次三版（价格型/情感型/稀缺型），流式生成；自动检查「说满话、像群发、未引客户具体情况」并重写；可收藏、复制、标记已发/已回/已到店 |
| 工作台 | 「今天该跟谁」按意向与断联时间排序，每人配最该推的车和一个写话术按钮；今日数据与近 6 个月统计 |
| 设置 | 多套模型配置（智谱、DeepSeek、Kimi、通义千问、硅基流动、Ollama 模板），四类任务分别指定模型，可拉取模型列表、测试连接、统计调用次数与费用 |

## 技术架构

```
┌──────────────────────────── app（主程序） ────────────────────────────┐
│  React 19 + TypeScript + Ant Design 6   ── WebView2 ──                 │
│  Rust（Tauri 2 后端）                                                  │
│    · SQLCipher 加密的 SQLite（密钥由机器码推导，不进文件）             │
│    · 模型 API key 走 Windows DPAPI 二次加密                            │
│    · OpenAI 兼容协议（流式、向量、语音转写），限流/超时自动重试         │
│    · Skype SILK（BSD-3）解码微信语音；sherpa-onnx 本机识别             │
└───────────────────────────────┬───────────────────────────────────────┘
                                 │ 命令行调用，JSON 文件 + 退出码通信
┌───────────────────────────────┴──── engine（导入引擎） ──────────────┐
│  Python 3.10，PyInstaller 打成单个 exe，作为随行程序放在主程序旁边      │
│    · 从运行中的微信进程读取数据库密钥 → 解密本地库 → 建索引 → 导记录   │
│    · 带独立图形界面（PyQt6），也可单独当「微信记录导出工具」用          │
└───────────────────────────────────────────────────────────────────────┘
```

规模：约 2.7 万行代码（Rust 约 1.3 万、TypeScript 约 0.7 万、样式约 0.2 万、Python 约 0.5 万）。主程序 97 项自动化测试，导入引擎自测 104 项。

## 目录结构

| 路径 | 内容 |
|---|---|
| `app/` | 主程序：Rust 后端（`src-tauri/`）、React 界面（`src/`）、安装包配置、冻结测试素材（`fixtures/`）、界面驱动脚本（`tools/`） |
| `engine/` | 导入引擎：Python 源码、PyQt6 图形界面、命令行入口（`engine_cli.py`）、自测 |
| `docs/` | 产品介绍、技术交接文档、产品规划 |
| `LICENSE` | GPL-3.0 全文 |

## 快速开始

**环境要求**（Windows 10/11 x64）

| 软件 | 用途 |
|---|---|
| Node.js 24 | 编译界面 |
| Rust stable（msvc 工具链） | 主程序后端 |
| Visual Studio Build Tools 2022（C++ 工作负载） | 编译加密库 |
| Strawberry Perl | 编译 OpenSSL 时需要（缺了编不过） |
| WebView2 运行时 | 显示界面，Win10/11 自带 |
| Python 3.10 | 只在重新打导入引擎时需要 |

```powershell
cd app
npm install
npm run tauri dev        # 开发模式运行
cargo test --lib         # 跑主程序测试（在 app/src-tauri 下）
npm run tauri build      # 出 NSIS 安装包
```

两件需要手工准备的东西（仓库里不放，体积大）：

1. **本机语音识别运行库**：4 个 DLL，说明见 `app/src-tauri/vendor/sherpa-onnx/README.md`。不放的话本机转写不可用，其它功能照常。
2. **导入引擎 exe**：在 `engine/` 下按下面的步骤打包，然后 `npm run` 的前置脚本会自动拷到 `app/src-tauri/binaries/`。没有引擎时开发模式仍可跑，只是扫描和导入用不了（可用 `app/fixtures/` 里的虚构素材走流程）。

### 单独构建导入引擎

```powershell
cd engine
pip install -r requirements.txt
pip install pyinstaller
pyinstaller 微信记录导出.spec       # 产物在 engine/dist/微信记录导出.exe
python selftest.py                 # 引擎自测
python engine_cli.py --help        # 命令行入口（主程序走这条）
```

### 用虚构素材跑通全流程

`app/fixtures/` 是全部虚构的测试素材，配合 `fixtures/fake_model.py`（本地假模型服务）可以完全不接触真实聊天记录：导入 → 分析标签 → 车源三种进法 → 匹配 → 话术 → 工作台 → 语音转写 → 分析中断后继续。`app/tools/ui_drive.ps1` 按 JSON 步骤文件驱动真实窗口点击并把截图存下来，示例步骤见 `app/tools/ui_steps.*-example.json`（其中的 `<REPO_ROOT>` 换成仓库绝对路径）。

## 已知限制

- **绑定微信版本**：引擎只支持 Windows 版微信 4.x 与 64 位 Win10/11；微信 3.x 不支持。微信升级若改了存储格式或取密钥方式，引擎要跟着改。
- **安全软件与签名**：读进程内存、解密数据库容易被杀软误判（开发机上开着 360 时被拦过）。安装包与引擎均无数字签名，首次运行 Windows 会弹「已保护你的电脑」。
- **数据绑机器**：加密库密钥由机器码推导，换机或重装系统后旧库打不开；「加密备份/还原」尚未实现，存了真实数据的机器不要重装系统。
- **未完成的规划项**：TXT/Excel/Word 文件导入、快照导入、标签人工修正界面、数据管理（备份还原/导出 Excel）、M2 授权收费与 M3 发布准备（代码签名、自动更新、试用限制、用户协议）。
- **验证程度**：功能在虚构数据上端到端验证过；真实语料上的提示词校准、真实微信语音转写、批量真实导入都没有做过。详见 `docs/项目介绍.md` 第六节。

## 合规与免责（请务必阅读）

- 本程序处理的是**他人的微信聊天记录**，属于个人信息。请只在你自己的账号、自己的设备上，为合法业务目的使用；使用者需按所在地法律（在中国大陆为《个人信息保护法》）自行完成告知、同意、最小化等合规义务。
- 分析时聊天文字会发给**使用者自行配置的大模型接口**，可能是第三方云服务，数据出不出本机由你的配置决定。
- 读取本机微信数据库依赖对微信进程内存的访问，请确认这在你所在地区与你的使用场景下是合法的。
- 本项目按现状提供（AS IS），不作任何担保。使用者对自己导入、存储、发送的全部内容负责。

## 参与贡献

欢迎 issue 与 PR。提交前请确认 `cargo test --lib`（主程序）与 `python selftest.py`（引擎）都能通过，并且**不要**提交任何真实聊天记录、客户信息、API key 或密钥文件。

## 许可证

[GNU General Public License v3.0](LICENSE)（GPL-3.0-only）。

选择 GPL 的直接原因：导入引擎的图形界面使用 PyQt6（GPL v3），整个发布物因此必须是 GPL 作品。第三方组件清单与许可见 `docs/项目介绍.md` 附录；主程序仅通过命令行调用引擎。

如需以其它方式（例如闭源）分发，必须自行处理 PyQt6 的许可问题（去掉图形界面只留命令行入口，或购买 Qt 商业许可）。
