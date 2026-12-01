# Haven iOS Phase 1 报告：后端适配与文件访问

**日期**：2026-12-01
**分支**：`feature/ios-support`
**范围**：保险库沙盒路径、多选文件导入、临时副本清理、iOS 侧编译与测试验证

---

## 1. 完成内容

| 项 | 结果 |
|---|---|
| 保险库沙盒路径 | ✅ 移动端固定使用 `app_data_dir`，无需目录选择器 |
| 多选文件导入 | ✅ 复用系统文件选择器（`directory: false, multiple: true`） |
| 文件夹导入 | ✅ 移动端隐藏（macOS 保留原功能） |
| 沙盒明文副本清理 | ✅ 导入成功/失败/取消后均清理，只删除沙盒内副本 |
| Rust 后端 iOS 编译 | ✅ `cargo check --target aarch64-apple-ios` 通过 |
| iOS 模拟器构建启动 | ✅ 构建、安装、启动均成功 |
| iOS 加密核心运行验证 | ✅ 149 个 Rust 测试在 iOS 模拟器内真实通过 |

---

## 2. 关键修改文件

### `src-tauri/src/lib.rs`（+91/−4）

| 改动 | 说明 |
|---|---|
| 新增 `platform_info` 命令 | 返回 `{ mobile, os, appDataDir, documentDir }`，用 `cfg!(mobile)` 判断，不引入新依赖 |
| 新增 `cleanup_picked_copies()`（`#[cfg(mobile)]`） | iOS 选择器 `asCopy` 复制到沙盒的文件，导入结束后删除 |
| 新增 `cleanup_copies_inside()` | 纯函数：只删除位于给定根目录（应用 tmp / `Documents/Inbox`）内的路径 |
| `import_files` 命令调整 | 成功、失败、取消三种结局都执行清理；桌面端为空操作 |
| 新增 `mobile_tests` | 验证「沙盒内副本被删除、沙盒外用户文件保留」 |

**安全说明**：删除仅限应用沙盒临时目录内的副本，用户原始文件不在这些路径下，不会被删除。界面与文档均未把此操作描述为安全擦除。

### `src/lib/vaultClient.js`（+18）

- 新增 `getPlatformInfo()`，结果缓存，浏览器预览回退为桌面默认值。

### `src/components/CreateVaultPanel.vue`（+26/−7）

- 移动端：自动填入沙盒路径，隐藏「选择位置」按钮，显示「移动端保险库固定创建在应用沙盒内」。
- 桌面端：完全保持原行为。

### `src/components/VaultPanel.vue`（+7/−3）

- 移动端隐藏「导入文件夹」按钮与空状态里的文件夹导入提示。

**未改动**：`vault.rs`、`file_store.rs`、`session.rs`、`restore.rs`、`export_txn.rs`、`export_staging.rs`、保险库格式、Argon2id 参数、依赖版本、`tauri.conf.json`、capabilities。

---

## 3. 测试结果

### macOS 回归

| 命令 | 结果 |
|---|---|
| `cargo check` | ✅ |
| `cargo clippy --all-targets -- -D warnings` | ✅ 无警告 |
| `cargo fmt --check` | ✅ |
| `cargo test` | ⚠️ 264 passed / 1 failed（见下） |
| `npm run build` | ✅ |
| `node --test` | ✅ 158 passed |

**唯一失败**：`session::tests::exit_rejects_unlock_commit_and_does_not_restore_key` 报「解锁线程应返回: Timeout」。单独重跑该测试 **通过**（21.27s）。原因是该测试内置 2 秒等待预算，在与 iOS 构建/测试并行的高负载下超时，属于既有的时序敏感测试，与本次改动无关（本次未触碰 `session.rs`）。该偶发失败需后续单独处理，本次未修改。

### iOS 侧（真实在模拟器内运行，非仅编译）

用 `cargo test --target aarch64-apple-ios-sim --no-run` 生成测试二进制，再用 `xcrun simctl spawn booted` 在 iPhone 17 / iOS 26.3.1 里执行：

| 测试集 | 结果 |
|---|---|
| `vault::tests`（Argon2id / XChaCha20-Poly1305 / HKDF / 元数据校验） | ✅ 18 passed，0 failed（1 个手动基准 ignored），190.85s |
| `file_store::tests`（分块加密、加密索引、导入事务、完整性、导出暂存） | ✅ 128 passed，0 failed，5.93s |
| `session::tests` 关键三项：创建→解锁、导入→列表→校验→重启→解锁、非保险库目录拒绝 | ✅ 3 passed，0 failed，52.65s |
| `mobile_tests`（副本清理） | ✅ 1 passed |

这说明：**Argon2id（256 MiB 参数）、XChaCha20-Poly1305、分块加密、加密索引、导入流程在 iOS arm64 上真实可运行**，不只是编译通过。

### iOS 构建与启动

```
npx tauri ios build --debug --target aarch64-sim --ci
→ Finished 1 iOS Bundle at src-tauri/gen/apple/build/arm64-sim/Haven.app
xcrun simctl install/launch booted app.haven.desktop → PID 90066
```

截图：`docs/acceptance/20261201-ios-phase0/02-phase1-create-vault.png`、`03-phase1-launch.png`

---

## 4. 尚未解决的问题

### 4.1 单文件导出预计在 iOS 上失败（需原生桥，Phase 2 处理）

- `export_file` 走 `export_staging` + `export_txn`：需要**在与目标同卷的位置创建暂存目录**，再用 `renameatx_np(RENAME_EXCL)` 原子提交。
- iOS 的「存储到文件」返回的是 Files 提供者路径（应用沙盒外），应用无法在该目录旁创建暂存目录 → 预计返回 `EXPORT_STAGING_UNAVAILABLE`。
- 最小可行方案（建议 Phase 2）：iOS 上先在沙盒内生成解密成品，再用 `UIDocumentPickerViewController(forExporting:)` 交给系统导出；这需要一个小的原生桥接层（Tauri iOS 插件/Swift command），不属于当前 Rust 命令能覆盖的范围。

### 4.2 备份 / 恢复在 iOS 上暂不可用（需产品决策）

- 备份需要「选择目标目录」，恢复需要「选择备份目录」；`tauri-plugin-dialog` 的 iOS 实现不支持目录选择，且 `asCopy` 会把文件复制成孤立副本、丢失目录结构。
- 可选方向（需你确认后再做）：
  - A. 备份输出到应用 `Documents/Backups`（配合 Info.plist 文件共享，用户在“文件”App 中取走）；
  - B. 备份改为单一加密归档文件，走单文件导出通道；
  - C. 暂不支持 iOS 备份，界面显式标注。
- 当前界面**未隐藏**备份/恢复入口，因此 iOS 上点击会失败并报错，属于待处理项。

### 4.3 其他

- 模拟器中文显示为方块（环境缺 PingFang，Phase 0 已定位），按你的决定暂不改字体栈。
- iOS 上的 GUI 端到端点击（创建保险库、导入、导出）**未做人工验证**——模拟器无法由脚本点击，本次以模拟器内 Rust 集成测试作为替代证据，不冒充 GUI 通过。
- `src-tauri/gen/` 与 Xcode 工程未纳入版本库（已被 gitignore）。

---

## 5. Git 信息

```
分支：feature/ios-support
修改：src-tauri/src/lib.rs, src/lib/vaultClient.js,
      src/components/CreateVaultPanel.vue, src/components/VaultPanel.vue
新增：docs/acceptance/20261201-ios-phase0/02-phase1-create-vault.png
      docs/acceptance/20261201-ios-phase0/03-phase1-launch.png
      docs/IOS-PHASE-1-REPORT.md
```

---

## 6. 是否具备进入 Phase 2 的条件

**具备，但有前置决策。**

- ✅ 后端沙盒路径、文件导入、加密存储链路已在 iOS 上真实验证通过。
- ⚠️ 进入 Phase 2 前需要你确认两件事：
  1. iOS 单文件导出是否接受「原生导出桥」方案（新增少量 Swift 桥接代码）。
  2. iOS 备份/恢复选择 A/B/C 哪条路线。

在决策前，Phase 2 的移动端 UI 开发（列表、预览、布局）可以先行，不受这两项阻塞。
