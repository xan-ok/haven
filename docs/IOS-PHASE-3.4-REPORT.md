# Haven Phase 3.4 报告：iOS 原生隐私遮罩与生命周期保护

**日期**：2026-12-02
**分支**：`feature/ios-support`
**范围**：iOS 原生 App Switcher 快照遮挡、生命周期锁定衔接、前台重新认证恢复；不修改保险库格式、加密算法、密钥派生、USTAR 或 Phase 3.3 导出清理。

## 1. 需求边界与实现文件

PRD 的 MVP 平台为 macOS；本阶段按已确认的 iOS 任务扩展平台能力，并复用 FR-06、FR-07、FR-08 的锁定与密钥清理语义。本次没有调整 PRD、加密参数或安全核心。

| 文件 | 修改 |
|---|---|
| `src-tauri/src/ios_privacy.rs`（新增） | UIKit 不透明遮罩、WKWebView 隐藏兜底、scene/legacy 生命周期适配、代际门控及 3 项单元测试 |
| `src-tauri/src/lib.rs` | iOS 启动失败关闭、真实 WKWebView 注册、受控遮罩移除命令与代际查询命令 |
| `src/lib/vaultClient.js` | 原生恢复事件、代际查询及遮罩移除 IPC 封装 |
| `src/views/HomeView.vue` | 前台锁定、状态确认、双帧渲染、代际重试和 Web 第二层遮罩 |
| `docs/IOS-PHASE-3.4-REPORT.md` | 本报告 |

未修改 `vault.rs`、`session.rs`、`file_store.rs`、`archive.rs`、`mobile_export.rs`、Tauri 权限或依赖。

## 2. tao 生命周期核查与接入位置

实际版本为 Tauri 2.12.7、tao 0.37.3。源码核查结果：

- scene 路径：`sceneWillResignActive` 发送 `Focused(false)` 和 `WindowEvent::Suspended`；`sceneWillEnterForeground` 发送 `Resumed`；`sceneDidBecomeActive` 发送 `Focused(true)`。
- 非 scene 路径：`applicationWillResignActive` 发送 `Suspended`；`applicationWillEnterForeground` 发送 `Resumed`。
- 当前 `Info.plist` 没有 `UIApplicationSceneManifest`，tao 虽会注册 `TaoSceneDelegate`，但仅 hook scene 不能覆盖 legacy 路径。
- `with_webview` 在生命周期回调中异步派发到主线程，不能保证在系统快照前完成，因此只在启动阶段用它注册真实 WKWebView 指针，后台回调内不再查询 WebView。

最终没有新增 scene delegate、AppDelegate 或事件循环，只适配 tao 已使用的两个原生类：

| 类 | 方法 | Haven 行为 |
|---|---|---|
| `TaoSceneDelegate` | `sceneWillResignActive:` | 同步遮挡并启动 Rust 锁定，再调用原 tao IMP |
| `TaoSceneDelegate` | `sceneDidBecomeActive:` | 调用原 tao IMP，再进入受控恢复流程 |
| `AppDelegate` | `applicationWillResignActive:` | 与 scene 使用同一 `suspend_native` 入口 |
| `AppDelegate` | `applicationDidBecomeActive:` | 与 scene 使用同一 `resume_native` 入口 |

tao 未提供 legacy `applicationDidBecomeActive:`，因此使用 Objective-C runtime `class_addMethod` 添加签名 `v@:@` 的最小方法；若目标类已经提供该方法，则保存并调用原 IMP。`applicationWillEnterForeground:` 不再被误用为 active 信号，因此控制中心式的 `WillResignActive → DidBecomeActive` 和 legacy 冷启动都有恢复入口。

安装时先解析既有 Method 和原 IMP，检查全部通过后才提交替换。新增 DidBecomeActive 成功后不再存在失败分支。iOS setup 中任一原生安装、主 WebView 查找或句柄注册失败都会返回静态错误并中止启动，不记录用户路径或内容。

## 3. 遮罩显示时机

scene 与 legacy 的非活动回调均在主线程同步执行：

1. `CoverGate` 将状态置为 inactive，并在每次 active → inactive 转换时递增代际；同一阶段的重复回调不重复递增。
2. 立即对 WKWebView 调用 `setHidden:true`，作为 UIView 创建失败时的同步兜底。
3. 创建或复用全屏 `UIView`，设置 `systemBackgroundColor`、`opaque=true` 和宽高自动调整掩码。
4. 将遮罩加入所属 `UIWindow` 并置于顶层，执行布局后调用 `CATransaction flush`。
5. 启动独立 `spawn_blocking` 执行现有 `AppState::lock()`，再调用原 tao IMP。

若窗口查找或 UIView 创建失败，WKWebView 仍保持隐藏，所有提前返回路径都执行事务刷新。遮罩内存所有权由一次 `alloc/init` 与一次 `addSubview` 持有；移除时执行 `removeFromSuperview` 和一次配平 `release`。

原生显示不依赖 Web `visibilitychange`。Web 遮罩和 Web 锁定继续保留，但只是第二层保护。

## 4. 前台恢复、Rust 锁定与重新认证

### 时序

1. scene 或 legacy 的真正 `DidBecomeActive` 回调只将门控置为 active，并发送带当前代际的 `haven://mobile-resumed`；**不会直接移除遮罩**。
2. 前端开启 Web 遮罩，调用 `lockVault()`，再读取真实后端状态。若后端仍为 `unlocked`，保留两层遮罩并重试。
3. 前端等待 `nextTick()` 和两次 `requestAnimationFrame`，使非解锁页面及 Web 遮罩参与绘制。
4. `dismiss_mobile_privacy_cover` 在 Rust 阻塞线程再次执行 `AppState::lock()`；锁定忙或状态仍为 `unlocked` 时失败关闭。
5. 命令派发到主线程，只有 **scene active 且 expected 等于当前代际** 才移除原生遮罩、解除 WKWebView 隐藏并刷新事务。
6. 只有原生命令返回实际移除成功，且前端本地流程仍是当前代际，才移除 Web 遮罩。

重试始终复用最初捕获的原生代际，不重新读取并认领更新代际。旧异步流程不能占用当前流程的重试定时器。锁定或状态确认失败时继续遮挡；尚未取得代际时不自动读取新代际，等待下一次原生事件。

### 三个机制保持独立

| 机制 | 职责 | 不能替代的能力 |
|---|---|---|
| Rust `AppState::lock()` | 清理会话主密钥并阻止密钥操作 | 不负责 UIKit 快照遮挡 |
| UIKit 遮罩 + WKWebView 隐藏 | 在系统非活动快照前隐藏原生/Web 内容 | 不代表主密钥已清理 |
| 前台锁屏与主密码认证 | 防止直接恢复到已解锁界面 | 不负责系统快照生成时机 |

`LOCK_BUSY` 仍沿用既有语义：任务未退出时不伪报已锁定，隐私界面保持遮挡并使用原代际重试；没有为生命周期接入修改安全核心。

## 5. 检查与测试结果

### 静态检查与自动化测试

| 命令 | 最终结果 |
|---|---|
| `cargo fmt --check` | 通过 |
| `cargo test --lib ios_privacy::tests` | **3 passed / 0 failed** |
| `cargo clippy --all-targets -- -D warnings` | 通过 |
| 全量 `cargo test` | **288 passed / 0 failed / 1 ignored**，205.28s；忽略项为既有手动 Argon2id 基准 |
| `cargo check --target aarch64-apple-ios` | 通过 |
| `cargo clippy --target aarch64-apple-ios -- -D warnings` | 通过 |
| `cargo clippy --target aarch64-apple-ios-sim -- -D warnings` | 通过 |
| `npm test` | **158 passed / 0 failed** |
| `npm run build` | 通过；保留现存 chunk 大小及 pdf.js `eval` 警告 |
| `SDKROOT=... npx tauri build --debug --no-bundle` | 通过，生成 `src-tauri/target/debug/haven` |

新增门控测试覆盖：旧恢复代际不能移除新遮罩、inactive 时当前代际也不能移除、重复原生回调不推进代际或重复签发恢复。全量既有测试继续覆盖主密钥清理、锁定后访问拒绝、锁定忙和退出清理，未发现原生接入导致 Rust 锁定失效。

macOS 构建曾因为 Command Line Tools SDK 的 `libobjc.A.tbd` 架构解析失败；最终对 Tauri 命令显式使用 `xcrun --sdk macosx --show-sdk-path` 后通过。该问题不是源码回归。

### iOS 模拟器实际运行

环境：iPhone 17、iOS 26.3 模拟器，UDID `77772306-3D63-4D53-9816-80BDDF00DCB9`。每次均先构建 `aarch64-apple-ios-sim` staticlib，复制到 Xcode 实际读取的 `gen/apple/Externals/arm64/Debug/libapp.a`，用 `cmp` 确认一致，再执行 clean build、安装和启动。

最终版本证据：

| 场景 | 截图 | 实际观察 |
|---|---|---|
| 冷启动后前台 | `/tmp/haven-p34-final4-initial.png` | 正常显示 Haven 非解锁首页，没有长期遮挡 |
| 单次进入 App Switcher | `/tmp/haven-p34-final4-switcher.png` | Haven 卡片为完整不透明空白，未显示 Haven Web 内容 |
| 连续四轮快速前后台切换后的最终快照 | `/tmp/haven-p34-final4-rapid-switcher.png` | 最终 Haven 卡片仍完整遮挡，没有提前消失 |
| 快速切换后返回前台 | `/tmp/haven-p34-final4-foreground.png` | 恢复流程完成后遮罩移除，正常界面可继续使用 |

这些截图只证明上述最终 Debug 模拟器构建和当前 scene 路径中的可观察结果。**不据此声称所有真机、legacy、锁屏或系统场景的 App Switcher 快照保护已经通过。**

Xcode 链接保留工具链警告：某 `try_catch.o` 按 iOS Simulator 26.2 构建，而工程链接 deployment target 为 15.0；本次构建和运行未因此失败。

最终改动经过项目 `rust-security-review` 子代理只读复审；修复 scene/legacy 覆盖、真实 DidBecomeActive、安装失败关闭及重试竞争后，未留下可证实的源码阻断项。审查未修改文件。

## 6. 尚未验证事项

以下必须保留给真机或专项验收，不能由编译、单元测试或当前模拟器截图替代：

1. 真机 App Switcher 快照，以及锁屏、控制中心、系统提示、旋转、scene 重连等生命周期组合。
2. 真正已解锁且含敏感内容的保险库：进入后台后主密钥清理、返回后显示主密码重新认证页，以及重新解锁的完整流程。
3. legacy 非 scene 路径的实际运行，包括其冷启动和控制中心式中断恢复；当前模拟器实际走的是 scene 路径。
4. 原生安装失败、UIView 创建失败、主线程派发失败等故障注入下的设备行为；源码已按失败关闭处理，但未声称完成设备级故障验收。
5. 当前模拟器未成功创建真实测试保险库，因此没有把空白首页快照描述为“已解锁敏感内容已被验证遮挡”。

## 7. Git 状态与回滚

- 实现提交：`50deec8` `feat(ios): 增加原生隐私遮罩与生命周期保护`
- 报告提交：`docs(ios): Phase 3.4 原生隐私遮罩与生命周期报告`
- 分支：`feature/ios-support`
- 远端 HEAD：推送后与本报告提交一致，最终哈希以 `origin/feature/ios-support` 为准
- 工作区：报告提交后无未提交变更

回滚时同时回退上述实现提交和报告提交即可恢复到 Phase 3.3；没有数据格式迁移或既有保险库兼容性问题。完成后暂停，等待审查，不启动 Phase 4。
