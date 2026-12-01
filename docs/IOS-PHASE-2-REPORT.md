# Haven iOS Phase 2 报告：移动端 UI 适配

**日期**：2026-12-01
**分支**：`feature/ios-support`
**范围**：iPhone 窄屏布局、安全区域、触控尺寸、功能入口裁剪

---

## 1. 完成页面清单

| 页面 | 适配内容 | 状态 |
|---|---|---|
| 首页 / 保险库入口 | 窄屏内边距 + 安全区、按钮全宽、文案换行 | ✅ |
| 创建保险库 | 移动端隐藏「选择位置」，显示沙盒固定说明 | ✅（Phase 1 已完成，本阶段校验） |
| 解锁保险库 | 按钮全宽、隐藏「打开其他保险库 / 从备份恢复」 | ✅ |
| 文件列表 | 工具栏换行、搜索框独占一行、缩略图动作按钮加大 | ✅ |
| 文件导入 | 多选文件；隐藏文件夹导入 | ✅ |
| 文件详情 / 预览 | 沿用现有弹层，窄屏卡片内边距与圆角适配 | ✅（结构层） |
| 文件导出 | **移动端已隐藏**（见第 5 节待确认项） | ⚠️ 待决策 |
| 设置 / 主题中心 | 沿用现有主题面板，未做定向改造 | ➖ 本阶段未动 |

---

## 2. 关键修改文件

| 文件 | 改动 |
|---|---|
| `index.html` | viewport 增加 `viewport-fit=cover`，启用安全区变量 |
| `src/styles.css` | 新增 `@media (max-width: 560px)` 移动端块（约 +95 行）：安全区 padding、`-apple-system` 外观按钮避让刘海、整屏纵向布局、触控目标最小高度 36px、按钮全宽、工具栏换行、输入框 16px（防 iOS 聚焦缩放）、路径换行、页脚居中换行 |
| `src/views/HomeView.vue` | 新增 `mobile` 状态；移动端隐藏「打开已有保险库 / 重新选择位置」 |
| `src/components/UnlockPanel.vue` | 新增 `mobile` 状态；移动端隐藏「打开其他保险库 / 从备份恢复」 |
| `src/components/VaultPanel.vue` | 移动端隐藏：文件夹导入、单文件导出（列表/网格两处）、批量导出、文件夹导出、备份保险库、恢复保险库 |
| `docs/acceptance/.../04-phase2-welcome.png`、`05-create-page.png` | 模拟器截图 |

**未改动**：任何 Rust 代码、加密核心、保险库格式、依赖、`tauri.conf.json`、capabilities。

---

## 3. 中文字体验证结论（已撤销试改）

按要求做了最小验证后**撤销**：

| 尝试 | 结果 |
|---|---|
| `-apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Songti SC", ..., sans-serif` | ❌ 仍是方块 |
| `-apple-system, BlinkMacSystemFont, "Songti SC", "PingFang SC", ...`（宋体前置） | ❌ 仍是方块 |
| `-apple-system, "Hiragino Sans GB", "Songti SC", ...` | ❌ 仍是方块 |
| `-apple-system, sans-serif`（基线） | ❌ 方块 |
| 仅 `"Songti SC", serif`（无 -apple-system） | ✅ 正常 |

**结论**：iOS 26 模拟器运行时缺少 WebKit 可见的 CJK 回退字体，只要字体栈首项是 `-apple-system`，WebKit 就不再做中文回退。唯一能让模拟器正常显示的办法是把 `Songti SC` 放到栈首——这会让**真机上的中文全部变成宋体**，属于改变设计系统的排版，因此不作保留。

**真机待验收**：真实 iPhone 自带 PingFang SC，预计正常，但本次**未在真机验证**，不作为通过项。

---

## 4. 测试结果

| 项 | 命令/方式 | 结果 |
|---|---|---|
| 前端构建 | `npm run build` | ✅ 438ms |
| 前端单测 | `node --test` | ✅ 158 passed / 0 failed |
| macOS Rust 编译 | `cargo check` | ✅ |
| iOS 模拟器构建 | `npx tauri ios build --debug --target aarch64-sim --ci` | ✅ 产出 Haven.app |
| iOS 安装与启动 | `simctl install/launch` | ✅ PID 92000 |
| 窄屏布局生效 | 模拟器截图 `04-phase2-welcome.png` | ✅ 卡片满宽 14px 边距、外观按钮避开刘海、页脚居中换行 |
| 中文显示 | 模拟器截图 | ❌ 方块（环境限制，见第 3 节） |
| 创建/解锁/列表/导入页面 GUI | 模拟器点击 | ❌ **未执行** |
| 键盘弹出布局 | 模拟器 | ❌ **未执行** |
| macOS 界面回归 | — | ⚠️ 仅完成构建与单测；CSS 改动全部位于 `@media (max-width:560px)`，桌面最小窗口 860px 不会命中；未做 macOS 窗口目视回归 |

### 为什么 GUI 页面未验证（如实说明）

尝试了三条自动化路径均不可行：
1. `xcrun simctl` 没有点击 API；
2. AppleScript `click at` 报错 `-25204`（辅助功能权限不可用，且不能要求用户手动授权）；
3. `key code` 键盘事件可发出，但 WKWebView 无 Tab 焦点，界面无响应。

因此**创建页、解锁页、文件列表、导入、键盘遮挡**这几项没有任何通过证据，不以「结构正确」冒充通过。

---

## 5. 需要确认的偏差：文件导出入口已隐藏

任务清单把「文件导出入口」列在**保留**项，但同时要求「不要保留点击后报错的按钮」「需与已实现的实际能力一致」。

Phase 1 已确认：iOS 单文件导出依赖「同卷暂存 + `renameatx_np` 原子提交」，而系统保存对话框返回的是沙盒外 Files 路径，预计直接失败；原生导出桥尚未实现。

**当前处理**：移动端隐藏全部导出入口（单文件、批量、文件夹），避免出现必然报错的按钮。

**如需保留**：删掉 `VaultPanel.vue` 中 4 处 `v-if="!mobile"`（单文件两处、批量一处、文件夹一处）即可恢复入口，但需要同时接受「iOS 上点击会失败」或先完成原生导出桥。

---

## 6. 未完成事项

1. GUI 端到端目视验收（创建、解锁、列表、导入、键盘遮挡）——需要人工在模拟器或真机操作。
2. 真机中文显示验收。
3. iOS 文件导出（原生桥）与备份/恢复方案（Phase 1 已列为待决策）。
4. macOS 窗口目视回归（可随时补做）。

---

## 7. Git 信息

```
分支：feature/ios-support
工作区：见提交记录（本报告与 5 个文件一并提交）
未改动：Rust 源码、tauri.conf.json、依赖清单
```