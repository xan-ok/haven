# Haven iOS Phase 0 执行报告

**日期**：2026-12-01
**分支**：`feature/ios-support`（基于 `main` @ `d3bd433`）
**目标**：跑通 iOS 工程初始化、Rust 编译、模拟器构建与启动，摸清文件访问路径

---

## 1. Skills 检查结论（简要）

| Skill | 用途 | 本阶段使用情况 |
|---|---|---|
| `feature-development` | Haven 功能开发流程（PRD 对齐 / 范围控制 / 测试 / 汇报） | 后续功能开发主流程 |
| `rust-security-review` | Rust 密钥生命周期、加密、元数据校验专项审查 | Phase 1 改动 lib.rs 后复审 |
| `test-and-acceptance` | 按需求验收、补充测试、报告通过/失败/未验证 | 每阶段验收 |
| `implementation-workflow` / `product-acceptance` | 通用实现与验收流程 | 按需 |
| `root-cause-debugging` | 构建或运行异常时定位根因 | 构建失败时 |
| `ui-ux-pro-max` / `impeccable-review` | 移动端 UI 设计、界面评审 | Phase 2 UI 开发时 |
| `TRAE-browseruse` / `playwright-cli` | WebView 前端交互验证 | 移动端 UI 联调时 |

结论：现有 Skills 已覆盖本项目的开发、安全审查、验收和 UI 流程，无需新增 Skill，也不重复造轮子。

---

## 2. iOS 开发环境检查

| 项 | 结果 |
|---|---|
| 主机 | macOS Apple Silicon，可做 iOS 开发 |
| Xcode | **26.3 (17C529)**，`xcode-select` 指向 `/Applications/Xcode.app/Contents/Developer` |
| CocoaPods | 1.16.2（可升级到 1.17.0，不影响当前构建） |
| XcodeGen | 2.44.1，Tauri 自动调用生成工程 |
| Rust targets | ✅ `aarch64-apple-ios`、`aarch64-apple-ios-sim`、`x86_64-apple-ios` 均已安装 |
| Tauri CLI | 2.12.6（与 tauri 2.12.7 匹配） |
| 模拟器 | iOS 26.3.1 / iOS 18.6 运行时均可用，含 iPhone 17、iPhone 16 Pro 等 |

**结论**：本地开发与模拟器调试条件齐备，无需用户手动安装任何东西。真机调试与 App Store 发布仍需 Apple Developer 账号（$99/年）。

---

## 3. iOS 工程初始化

```
$ npx tauri ios init --ci
Created project at src-tauri/gen/apple/haven.xcodeproj
```

- 生成位置：`src-tauri/gen/apple/`（已被 `.gitignore` 的 `src-tauri/gen/` 覆盖，不进入版本库）
- Bundle Identifier：`app.haven.desktop`（沿用现有 identifier，未改动 `tauri.conf.json`）
- CFBundleVersion：自动写为 `0.1.3`

---

## 4. Rust 平台条件编译修改

### 唯一源码改动：`src-tauri/src/lib.rs`

| 位置 | 改动 | 原因 |
|---|---|---|
| L386-390 | `install_menu()` 增加 `#[cfg(desktop)]` | `tauri::menu` 在 iOS 上被 `cfg(desktop)` 剔除，否则编译报 E0432 |
| L428-441 | Builder 拆为两步：桌面端才挂 `.on_menu_event(...)` | `on_menu_event` 在 iOS 上不存在（E0599） |
| L458-460 | `install_menu(app.handle())?` 增加 `#[cfg(desktop)]` | 同上 |

**未改动**：加密核心（vault.rs / file_store.rs）、会话与密钥管理（session.rs）、保险库格式、Argon2id 参数、依赖版本、`tauri.conf.json`、capabilities。

### 编译验证

| 命令 | 结果 |
|---|---|
| `cargo check --target aarch64-apple-ios` | ✅ 通过（4.6s） |
| `cargo check`（macOS 宿主） | ✅ 通过 |
| `cargo clippy --all-targets -- -D warnings` | ✅ 无警告 |
| `cargo fmt --check` | ✅ 通过 |

说明：审计报告中提到的 `#[cfg(target_os = "macos")]` → `target_vendor = "apple"`（file_store.rs / restore.rs）本阶段**未修改**。原因是这些分支在 iOS 上会走安全降级路径（非原子 rename），不影响编译，属于后续按需优化项，先控制改动范围。

---

## 5. 模拟器构建与启动结果

```
$ npx tauri ios build --debug --target aarch64-sim --ci
Finished 1 iOS Bundle at:
  src-tauri/gen/apple/build/arm64-sim/Haven.app
```

| 步骤 | 结果 |
|---|---|
| 前端构建（`npm run build`） | ✅ |
| Rust 交叉编译（`aarch64-apple-ios-sim`） | ✅ |
| Xcode 链接 + 打包 .app | ✅ |
| 安装到 iPhone 17 模拟器（iOS 26.3.1） | ✅ `INSTALL OK` |
| 启动 | ✅ `app.haven.desktop: 79558`，进程存活 |
| 首屏渲染 | ✅ 界面结构、配色、按钮、版本号 `v0.1.3` 正常 |

截图证据：`docs/acceptance/20261201-ios-phase0/01-launch.png`

---

## 6. 需要解决的关键问题

### 6.1 模拟器中文显示为方块（环境问题，非应用缺陷）

首屏所有中文显示为缺字方块，仅拉丁字符正常。

**已定位根因（有对照实验）**：
1. 在模拟器 Safari 中打开测试页 `-apple-system, 'PingFang SC'` → 中文同样是方块；
   同一页面 `'Songti SC', serif` → 「宋体中文测试」正常显示。
2. 检查模拟器运行时字体目录：`LanguageSupport/` 只有 `Kohinoor.ttc`，**没有 PingFang.ttc**；PingFang 仅以 `FontServices.framework/CorePrivate/PingFangUI.ttc` 形式存在（系统 UI 用，WebKit 取不到）。

**结论**：iOS 26 模拟器运行时缺少 WebKit 可见的中文字体，属于本地环境限制，真实 iPhone 上有 PingFang SC。**暂不改样式**（避免为模拟器改动 macOS 排版）。若后续要在模拟器上验收中文界面，可在 `src/styles.css` 无衬线字体栈末尾追加 `"Songti SC"` 作为兜底，或真机验收。此项需产品决策。

### 6.2 文件夹选择在 iOS 上不可用（需适配）

- Haven 在 `src/lib/vaultClient.js` L66、L72 使用 `open({ directory: true })`：选择保险库父目录、导入文件夹。
- 检查 `tauri-plugin-dialog` 2.8.4 的 iOS 实现（`ios/Sources/DialogPlugin.swift` L116-133）：只传 `forOpeningContentTypes`，**没有处理 `directory` 参数，也没有指定 `UTType.folder`**，iOS 上会退回普通文件选择器。

**影响**：iOS 上无法「选择目录创建保险库」「选择文件夹递归导入」。
**建议方案（Phase 2）**：iOS 的保险库固定创建在 App 沙盒（`app_data_dir`），不需要用户选目录；文件夹导入改为「多选文件」或使用 `.zip` 打包导入。

### 6.3 文件访问 / Security-Scoped URL 的实际路径（已验证代码级）

`tauri-plugin-dialog` iOS 实现的两种模式：

| 模式 | 代码 | 行为 | Rust 能否直接读 |
|---|---|---|---|
| 默认（未设置 `fileAccessMode`） | `asCopy: true` | 系统把所选文件**复制**进 App 沙盒 | ✅ 可直接读写 |
| `fileAccessMode: "scoped"` | `asCopy: false` | 返回 security-scoped URL | ❌ 插件**未调用** `startAccessingSecurityScopedResource`，直接读会失败 |

**结论**：第一版 iOS 应使用默认（复制）模式，Rust 端零改动即可读取。代价是沙盒内会短暂存在一份明文副本，需要在导入完成后清理（安全项，Phase 1 处理）。

### 6.4 其他待验证项（本阶段未做，不算通过）

- 应用内实际点击「创建保险库 / 导入」的完整交互链路（模拟器无自动点击工具，未做 UI 自动化）
- Argon2id（256 MiB）在真机上的内存表现
- 进入后台 / 锁屏时的自动锁定
- `src-tauri/gen/` 下的 Xcode 工程未纳入版本库（已 gitignore）

---

## 7. Git 状态

```
$ git branch --show-current
feature/ios-support

$ git status --porcelain
 M src-tauri/src/lib.rs
?? docs/IOS-COMPATIBILITY-AUDIT.md
?? docs/acceptance/20261201-ios-phase0/
?? docs/IOS-PHASE-0-REPORT.md
```

- 生产代码改动仅 `lib.rs` 三处条件编译，约 +12/-6 行
- 未修改加密核心、保险库格式、依赖、Tauri 配置
- macOS 构建未受影响（cargo check / clippy / fmt 全过）

---

## 8. 下一步建议（Phase 1）

1. iOS 保险库创建改为固定沙盒路径（去掉 `directory: true` 依赖）
2. 导入流程接入默认复制模式，并在加密后清理沙盒明文副本
3. `session.rs` 增加 iOS 后台/锁屏自动锁定
4. 真机验证 Argon2id 内存占用
5. 决定模拟器中文显示的兜底方案（字体栈追加 vs 仅真机验收）
