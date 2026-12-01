# Haven iOS Phase 2.1 报告：核心界面验收补充

**日期**：2026-12-01
**分支**：`feature/ios-support`
**范围**：iOS GUI 自动化可行性验证 + macOS 界面回归

---

## 1. 自动化 GUI 测试方案结论

**结论：XCUITest 基础设施可用，但交互级自动化在本项目不可行，已停止投入。**

### 已实际跑通的部分

在本机 Xcode 工程中新增 UI 测试 target（`haven_ui_tests`），`xcodebuild test` 可正常构建、安装、启动应用并获取可访问性快照。启动阶段快照稳定可用。

### 遇到的硬阻塞（有日志证据）

| 现象 | 证据 |
|---|---|
| 点击 / 元素查询在首次快照后必然超时 | `Failed to tap "创建保险库" Button: Timed out while evaluating UI query`，日志显示 `Wait for app.haven.desktop to idle` 耗满 60s 后连续 3 次查询重试失败 |
| 仅取快照不查询时正常 | `app.debugDescription` 在启动后 12s 内可正确输出完整元素树 |
| 开启「减弱动态效果」无效 | 设置 `ReduceMotionEnabled=true` 后重跑，仍卡在同一处 idle 等待 |
| 坐标点击同样失败 | `Tap Target Application[0.50, 0.68]` 也在 idle 等待后超时 |

**根因判断**：Tauri 使用的 WKWebView 在 XCUITest 看来永不进入 idle（quiescent）状态，因此所有需要「等待应用空闲」的交互动作都会超时。这不是本项目代码问题，也不是测试写得不对，属于 XCUITest × WKWebView 的已知限制。

**绕开它需要**：要么引入测试专用的「禁用动画 / 上报空闲」钩子（改生产代码），要么换用 WebDriverAgent / idb 等另一套驱动（重架构）。两者都属于「大规模改造测试架构」，按任务约束不再投入。

### 保留产物

`tests/ios-ui/CoreFlowUITests.swift`：包含完整的「创建 → 输入 → 键盘 → 列表 → 锁定 → 重启 → 解锁」测试脚本与快照辅助方法。当前只能稳定运行「启动 + 单次快照」，保留作为后续换驱动方案时的脚本基础。
注：UI 测试 target 是通过修改 `src-tauri/gen/apple/project.yml` 加入的，该目录已被 gitignore，重新 `tauri ios init` 后会丢失，需要在 `project.yml` 中重新追加 target 定义。

---

## 2. 实际操作通过的证据

### 2.1 iOS（模拟器运行时快照，非截图猜测）

通过 XCUITest 快照读取应用**运行时**的可访问性树，得到以下事实：

**欢迎页**（无保险库状态）
```
Button  '外观'
StaticText 'Haven' / '你的文件，只属于你。'
Button  '创建保险库'
StaticText 'v0.1.3' '数据保存在本机' '无需联网'
```
→ **不存在**「打开已有保险库」「重新选择位置」，证明移动端入口裁剪生效。

**保险库不可用页**（配置指向不存在的目录时）
```
Button '外观'
StaticText '保险库不可用' / '找不到你的保险库' / 路径说明
Button '创建新保险库'
Button '重试'
```
→ 既有错误页在 iOS 上正常工作，且未出现任何桌面专属入口。

### 2.2 macOS（真实应用操作 + 截图）

在隔离环境（`HOME=/tmp/haven-mactest`，不触碰任何真实保险库）中启动 macOS 应用并实际操作：

| 项 | 结果 | 截图 |
|---|---|---|
| 首页 | ✅ 「创建保险库」+「打开已有保险库」均存在 | `09-macos-welcome.png` |
| 创建页 | ✅ 「选择位置」按钮存在，可打开原生目录选择器并选中目录 | `10-macos-create-with-location.png` |
| 文件列表 / 工具栏 | ✅ 创建测试保险库后进入列表 | `11-macos-vault-list.png` |
| 文件夹导入入口 | ✅ 「导入文件夹」存在 | `11-macos-vault-list.png` |
| 备份 / 恢复入口 | ✅ 「备份保险库」「恢复保险库」均存在 | `11-macos-vault-list.png` |
| 空状态文案 | ✅ 仍包含「或用「导入文件夹」递归导入其中的普通文件」 | `11-macos-vault-list.png` |

macOS 的真实保险库（`~/Documents/haven-haven/我的保险库`）只观察到解锁页，**未解锁、未修改**。测试保险库创建在 `/tmp/haven-mactest`，已删除。

---

## 3. 测试结果汇总

| 项 | 状态 |
|---|---|
| iOS 模拟器启动与页面渲染 | ✅ 自动化快照确认（欢迎页） |
| 欢迎页入口裁剪 | ✅ 自动化快照确认 |
| 保险库不可用页 | ✅ 自动化快照确认 |
| 创建保险库页（iOS） | ⚠️ 未验证（交互被 idle 问题阻塞） |
| 解锁页（iOS） | ⚠️ 未验证 |
| 文件列表（iOS） | ⚠️ 未验证 |
| 导入界面（iOS） | ⚠️ 未验证 |
| 键盘弹出布局（iOS） | ⚠️ 未验证 |
| 中文显示（iOS） | ❌ 模拟器仍为方块（环境缺 PingFang，Phase 2 已确认并按要求未改字体栈） |
| 英文 / 数字显示（iOS） | ✅ 快照中 `v0.1.3`、路径等拉丁字符正常 |
| macOS 首页 / 创建 / 列表 / 工具栏 / 文件夹导入 / 备份恢复 | ✅ 实际启动并操作确认 |
| macOS 构建 | ✅ `cargo check` / `npm run build` / `node --test` 158 passed |

**未通过自动化验证的 iOS 交互项**，不做「结构正确即通过」的推断。

---

## 4. 说明：为什么 iOS 单页快照不能覆盖全部页面

尝试过两条低成本路径补齐：

1. 把 macOS 生成的测试保险库复制进模拟器沙盒 + 写 `vault-location.json`，让应用启动即停在解锁页 —— 配置能被读取（页面正确显示写入的路径），但 **`xcodebuild test` 每次运行都会重装应用，数据容器 UUID 随之变化**，绝对路径立刻失效，应用回到「找不到你的保险库」。
2. 用坐标点击代替元素查询 —— 同样卡在 idle 等待，见第 1 节。

两条都属于外部环境限制，继续尝试只会重复消耗时间。

---

## 5. 未解决 / 待决策

1. iOS 创建、解锁、列表、导入、键盘遮挡的 GUI 验收：需要在模拟器或真机上**人工点一遍**，或引入 WebDriverAgent 类驱动（成本较高）。
2. 模拟器中文缺字：真机预计正常，未在真机验证。
3. Phase 1 遗留：iOS 单文件导出（原生桥）、备份/恢复方案 A/B/C。

---

## 6. Git

```
分支：feature/ios-support
提交：见本次 commit
新增：tests/ios-ui/CoreFlowUITests.swift
       docs/acceptance/20261201-ios-phase0/09-macos-welcome.png
       docs/acceptance/20261201-ios-phase0/10-macos-create-with-location.png
       docs/acceptance/20261201-ios-phase0/11-macos-vault-list.png
       docs/IOS-PHASE-2.1-REPORT.md
删除：docs/acceptance/20261201-ios-phase0/05-create-page.png（Phase 2 截图实际停留在欢迎页，名称有误导）
```

未改动：任何生产代码（Rust / Vue / CSS / 配置）、加密核心、保险库格式、依赖。
