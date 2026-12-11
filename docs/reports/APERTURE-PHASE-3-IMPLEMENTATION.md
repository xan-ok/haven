# Haven Aperture · Phase 3 Vault Entry 实施与验收

基线为 `feature/ios-support` 的 `159dc50c646bc529e2ae4eb9ae80150d0cca91d8`。[评审通过的设计和原型](APERTURE-PHASE-3-DESIGN.md)

## 实施

| 区域 | 交付 |
| --- | --- |
| 欢迎 | 正式 Aperture SVG、Haven 字标、中文主句、英文品牌署名。Ink 深墨与 Paper 暖纸区分画布和品牌面。底部操作直接进入既有创建流程，外观沿用主题中心。标志进入约 200ms，减少动态效果时即时呈现。 |
| 锁定 | 保险库名称、主密码、字段旁错误、全宽主操作和备份恢复。位置默认折叠。键盘出现时按可见视口压缩布局，字段聚焦即收起弹性留白，减少 WKWebView 将名称滚出视口的情况。极矮视口保留纵向滚动。 |
| 密码 | 使用原生输入和表单，保留自动填充、粘贴、输入焦点与选区处理。显示/隐藏控件为 44 × 44 pt。共享提交保护阻挡重复请求。提交以及应用隐藏时重新遮蔽密码。 |
| 状态 | 等待真实解锁结果时保留布局并显示提交状态。收到真实的已解锁状态才进入 Photos，焦点转到工作区标题。创建、错误清理、不可用与恢复继续沿用原有业务路径。 |
| 安全与平台 | `#unlock-title` 保持可布局，`data-vault-view` 继续依据真实视图。原生 Scene、锁定事务、代际、遮罩和揭幕协议沿用。组件展示参数默认桌面行为，入口样式限定在 iOS 壳或 iOS 专属类中。 |

| 文件 | 职责 |
| --- | --- |
| [HomeView.vue](../../src/views/HomeView.vue) | iOS 入口分流、视觉视口、解锁反馈与工作区焦点 |
| [UnlockPanel.vue](../../src/components/UnlockPanel.vue) | iOS 密码字段和反馈、原有解锁及归档恢复衔接 |
| [VaultEntryMark.vue](../../src/ios/VaultEntryMark.vue)、[vaultEntry.css](../../src/ios/vaultEntry.css)、[vaultUnlock.css](../../src/ios/vaultUnlock.css) | Aperture 品牌组合、两种主题、入口及键盘布局 |
| [IosShell.vue](../../src/ios/IosShell.vue)、[aperture.css](../../src/ios/aperture.css)、[PhotoHome.vue](../../src/ios/PhotoHome.vue) | iOS 专属样式接入及焦点落点 |

## 检查和运行结果

| 验收 | 结果 |
| --- | --- |
| 前端 | `npm test` 173/173，`npm run build` 通过。有现有 PDF.js 直接使用 `eval` 的构建警告。仓库采用 Vue / JavaScript，类型相关检查由实际 SFC 和模块编译覆盖，无独立 TypeScript 入口。 |
| Rust、macOS | 格式检查、Clippy、macOS Release 构建通过。最终 Rust Release 314 通过、1 忽略。原生隐私协调器单项 6/6。macOS 欢迎和锁定的默认渲染分支在隔离浏览器检查，未进行 macOS 原生 GUI 全量验收。 |
| iOS 安装 | iPhone 18 Pro Max 模拟器，iOS 27.2。最终 Release 构建、测试执行器使用的包和已安装可执行文件 SHA-256 一致，均为 `c223ad791eff1d8ce9e190da101d19989cb39888ca8964451df4153f964b5213`。 |
| iOS 入口 | 最终包通过欢迎 Ink／Paper、打开创建、真实创建进入 Photos。竖屏键盘出现时名称、输入框和主按钮同时可见。横屏用例通过，键盘上方保留字段和主按钮，头部信息可随区域滚动。最大辅助字号下名称换行，辅助操作在可滚动区域。将专用测试库临时移至独立位置后，确认真实不可用页和重试入口，随后恢复原位置。 |
| iOS 解锁与隐私 | 最终包通过显隐示例输入、错误显示与重试、真实解锁进入 Photos、按 Home 后回前台重锁。VoiceOver 名称检查验证能读到密码字段及解锁按钮。真实录屏记录了提交状态。原生策略单测覆盖代际变更、旧回执和安全揭幕。 |
| 恢复 | iOS 原生归档选择器打开并取消后仍在锁定页。归档失败在隔离浏览器使用替身 IPC 检查，实际归档恢复写入由原有 Rust 回归覆盖。 |
| 视口、焦点与动效 | 隔离浏览器以实际 Vue 和替身 Tauri IPC 验证 320、375、430px，长名称、长错误、显隐选区、重复提交、不可用及成功焦点转移。CSS 减少动态效果媒体条件在浏览器验证。 |

Rust Debug 全量为 312 通过、2 失败、1 忽略。已有 `sidecar_unlink_failure_reports_cleanup_pending` 期望清理计数 1，实际 0，独立重跑通过。已有 `exit_rejects_unlock_commit_and_does_not_restore_key` 报「解锁线程应返回: Timeout」，Debug 独立重跑同样超时。两个用例在最终 Release 全量测试中均通过。

Xcode 首次链接因命令行覆盖遗漏 Swift 搜索路径失败，恢复默认路径后通过。iOS 27.2 冷启动的两次 XCTest 报辅助功能初始化超时，释放旧 Haven 专用模拟器并预热后，最终包的各项用例分批通过。初跑的显隐测试查询未捕捉到实际明文，归档测试使用了错误的取消标签。复跑同时核对显隐状态与真实画面，并实际操作系统 `Cancel`。iPhone 13 mini（iOS 26.3.1）曾保存 Snow 主题，部分中文 WebView 文本显示缺字方框，仍需在该运行时复核。

## 运行截图

以下截图均来自最终 iPhone 18 Pro Max 模拟器新包。竖屏逻辑视口为 440 × 956 pt，横屏为 956 × 440 pt。键盘和提交瞬态使用原始模拟器录屏帧。横屏帧旋转为阅读方向，其他为原始屏幕截图。显隐画面只使用故意错误的演示输入。

| 状态 | 截图 |
| --- | --- |
| Ink 欢迎 | [01-welcome-ink.png](aperture-phase3-implementation-assets/01-welcome-ink.png) |
| Ink 锁定 | [02-locked-ink.png](aperture-phase3-implementation-assets/02-locked-ink.png) |
| Paper 最大辅助字号 | [03-locked-paper-maximum-type.png](aperture-phase3-implementation-assets/03-locked-paper-maximum-type.png) |
| Paper 锁定 | [04-locked-paper.png](aperture-phase3-implementation-assets/04-locked-paper.png) |
| Paper 横屏键盘 | [05-landscape-system-keyboard.png](aperture-phase3-implementation-assets/05-landscape-system-keyboard.png) |
| Paper 欢迎 | [06-welcome-paper.png](aperture-phase3-implementation-assets/06-welcome-paper.png) |
| Ink 进入原有创建页 | [07-create-entry.png](aperture-phase3-implementation-assets/07-create-entry.png) |
| Paper 竖屏系统键盘 | [08-portrait-system-keyboard.png](aperture-phase3-implementation-assets/08-portrait-system-keyboard.png) |
| Paper 显示错误示例输入 | [09-visible-demo-password.png](aperture-phase3-implementation-assets/09-visible-demo-password.png) |
| Paper 密码错误及字段清理 | [10-incorrect-password.png](aperture-phase3-implementation-assets/10-incorrect-password.png) |
| Paper 真实解锁进行中 | [11-unlock-in-progress.png](aperture-phase3-implementation-assets/11-unlock-in-progress.png) |
| Paper 成功进入 Photos | [12-unlocked-photos.png](aperture-phase3-implementation-assets/12-unlocked-photos.png) |
| Paper 后台返回重锁 | [13-background-relock.png](aperture-phase3-implementation-assets/13-background-relock.png) |

## 构建隔离及后续验收

初轮启用空的 Cargo 目标目录、独立 Xcode DerivedData 和新建 iOS 专用模拟器。键盘修订后再次清除该目录内的 Haven Simulator 编译产物，重新生成前端、Rust 静态库和新的 Xcode DerivedData，安装后逐一校验可执行文件。已有独立测试库和位置配置另存，保留现有保险库、备份、用户数据、签名及未跟踪资料。

当前生产状态返回固定保险库名称。长名称、长错误以及 320／375／430px 由隔离浏览器验证，因此未制作原生长名称截图。真机验收仍需复核系统自动填充、光标及选区、Reduce Motion、归档真实恢复、大字号交互，以及后台遮罩和原生揭幕全过程。

## Phase 3 收尾 · 键盘与无障碍

基线为 `ca2134046a8c9d048b69fdce4993c065d6ed69d5`。原验收图的密码框为空，按钮为禁用态。本轮检查输入后的启用态、错误后的按钮位置，以及通过屏幕按钮完成的重试。

- 锁定页把 WKWebView 的可见视口高度用作滚动区域的上限。键盘期间底部使用普通内边距，避免在已经缩小的视口上再次计入底部安全区。横屏收起品牌行与锁定说明中的状态标签，腾出操作空间。
- 提交时拦截可取消的编辑事件，保持当前输入焦点和系统键盘。请求使用提交时的密码，继续由原有守卫阻止重复提交。显隐切换在同一次用户手势中更新输入类型并恢复选区。
- 错误存在时，输入字段用 `aria-describedby` 指向可见错误并保留 `aria-invalid`。字段已聚焦时，错误仅由字段说明承载。焦点在其他控件时通过 assertive live region 通知。iOS 错误回调不再强制切换焦点。此前同时使用实时播报和字段说明时，模拟器曾捕获同一次读出包含两遍错误。
- 欢迎与锁定页直接渲染[正式 Aperture SVG](../design-review/haven-ios-brand-phase-0.5/assets/aperture-mark.svg)，保留 60 pt 与 24 pt 尺寸，描边使用当前主题强调色。装饰图形对辅助技术隐藏，Haven 字标可读。

最终构建清理专用 Cargo 的 Haven 模拟器目标，使用新 Xcode DerivedData 重新构建并覆盖安装。构建、测试和安装中核验的可执行文件 SHA-256 均为 `7bd2de7272ae5e3666995190d516551086cec521c76275d9554d9c92bffc3967`。使用 iPhone 18 Pro Max 模拟器、iOS 27.2 和独立测试库。未进行 iPhone 真机验收。现有保险库、备份和未跟踪资料保留。

前端测试 173/173，Vite 生产构建、iOS Simulator Release 和 macOS Release 构建通过。Rust 源码、原生锁定与揭幕协议、应用配置和依赖无改动。

### 最终模拟器结果

| 检查 | 结果 |
| --- | --- |
| Ink / Paper 竖屏系统键盘 | 两个主题均通过布局断言。库名、密码框、启用的主按钮完整位于系统键盘上方。密码错误后键盘保留，错误与主按钮同时显示，清空后的按钮呈禁用态。 |
| 点击主按钮重试 | Paper 用正确密码重试后进入 Photos。Ink 最终自动化运行已点击主按钮，但在 20 秒内未检测到 Photos，重试验收未通过。 |
| 正式 SVG | 欢迎页及锁定页均核对了 Ink / Paper 的标志呈现。 |
| VoiceOver | 输入框已具备条件式错误关联。最终模拟器用例导航到了密码字段，但未捕获错误读出，错误播报及去重验收未通过。 |
| 横屏系统键盘 | 键盘已展开。尝试滚动后，自动化仍未确认主按钮可点按，此项未通过。 |
| 密码显隐 | 通过。用系统键盘在测试字符串中移动光标，显示及重新隐藏后，无需重新点选输入框即可在原光标位置继续输入。 |

以下截图均取自本轮最终安装包。竖屏视口为 440 × 956 pt，截图原始分辨率为 1320 × 2868 px。

| 状态 | Ink | Paper |
| --- | --- | --- |
| 欢迎页与正式标志 | [01-welcome-ink.png](aperture-phase3-entry-fix-assets/01-welcome-ink.png) | [02-welcome-paper.png](aperture-phase3-entry-fix-assets/02-welcome-paper.png) |
| 锁定页与正式标志 | [03-locked-ink.png](aperture-phase3-entry-fix-assets/03-locked-ink.png) | [04-locked-paper.png](aperture-phase3-entry-fix-assets/04-locked-paper.png) |
| 原生键盘和启用的主按钮 | [05-keyboard-ink.png](aperture-phase3-entry-fix-assets/05-keyboard-ink.png) | [06-keyboard-paper.png](aperture-phase3-entry-fix-assets/06-keyboard-paper.png) |
| 错误、主按钮与原生键盘 | [07-error-keyboard-ink.png](aperture-phase3-entry-fix-assets/07-error-keyboard-ink.png) | [08-error-keyboard-paper.png](aperture-phase3-entry-fix-assets/08-error-keyboard-paper.png) |

横屏复测截图记录未通过状态。iPhone 18 Pro Max 模拟器，iOS 27.2，Paper，956 × 440 pt，系统键盘已展开，主操作未进入可见区域。[09-landscape-keyboard-diagnostic.png](aperture-phase3-entry-fix-assets/09-landscape-keyboard-diagnostic.png)

本轮仍有三项未通过验收：横屏主操作可达性、VoiceOver 错误播报、Ink 错误后成功重试。
