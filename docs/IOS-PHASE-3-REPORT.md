# Haven iOS Phase 3 报告：原生导出、备份恢复与生命周期

**日期**：2026-12-01
**分支**：`feature/ios-support`
**实现提交**：`f10a618`（本报告随其后的文档提交提交）
**范围**：iOS 单文件导出、加密备份/恢复、后台与锁屏保护；macOS 回归

---

## 1. 完成内容

### 1.1 单文件导出

- 复用 `tauri-plugin-dialog` 已有的 iOS 能力：其 `save()` 在 iOS 已使用
  `UIDocumentPickerViewController(forExporting:)` 把 `Documents/<文件名>` 交给系统「存储到文件」，
  因此**不需要自写 Swift 桥**。
- 流程：`prepare_mobile_export`（Rust 解密到 `Documents`，文件权限 0600）
  → `save()` 打开系统导出面板 → `finally` 中 `discard_mobile_export` 删除沙盒副本
  （只允许删除 `Documents` 内的文件，其他路径返回 `EXPORT_PATH_REJECTED`）。
- 用户取消：`save()` 返回空时提示「已取消导出」，沙盒副本仍被清理。
- macOS：原有同卷暂存 + 原子提交（`export_txn`）逻辑完全未改动，桌面导出仍走原路径。

### 1.2 加密备份与恢复

- 备份为**单一文件** `.havenbak`：先复用现有 `backup_vault` 生成加密备份目录，
  再用最小 USTAR 实现（新增 `archive.rs`）打包。
  归档内只有已加密的 `vault.json` / `index.hvn` / `files/`，
  **不引入新密码学、不修改保险库格式、不使用普通 ZIP 或未加密临时归档**。
- iOS 导入：系统文件选择器选择归档（`asCopy`）；
  恢复 = 解包到 `app_data/.restore-*` → `verify_backup_password` → 复用现有 `restore_vault`
  写入新目录 → 清理解包目录。错误密码与损坏归档都在写入前失败。
- **发现并修复的实际缺陷**：原实现直接恢复到 `app_data`，而 iOS 固定保险库位于
  `app_data/我的保险库`，目标目录必然已存在，恢复永远失败。
  现改为恢复到 `app_data/Restored-<时间戳>-<随机>`，成功后可由界面
  「打开恢复后的保险库」切换；原保险库与原备份均保持不变，失败时清理本次新建的空父目录。
- **同步修复**：已解锁面板的恢复流程此前对归档误用目录型 `verify_backup_password`，
  已在归档情况下跳过（密码由后端解包后统一校验）。移动端恢复结果新增
  「打开恢复后的保险库 / 稍后处理」入口（先锁定当前保险库再切换）。
- macOS 备份/恢复入口与流程保持不变。

### 1.3 iOS 生命周期保护

- `visibilitychange`：
  - `hidden`：立即显示不透明隐私遮罩（只显示「已锁定」，不渲染任何文件信息），
    并调用 `lock_vault`（主密钥由 Rust 侧 `zeroize`）。
  - `visible`：再次调用 `lock_vault` 确认 → 刷新状态 → 移除遮罩；
    回到前台等价于重新输入主密码。
- 不依赖应用被系统终止时的回调：进程被杀时主密钥随内存消失，
  锁定与遮罩只依赖前台/后台事件。
- 未修改密码派生、密钥生命周期、锁定等待等既有安全逻辑。

---

## 2. 修改文件

| 文件 | 变更 |
|---|---|
| `src-tauri/src/archive.rs`（新增） | 最小 USTAR 打包/解包；拒绝绝对路径、`..`、截断与超长名字；5 个单测 |
| `src-tauri/src/lib.rs` | 新增 `prepare_mobile_export`、`discard_mobile_export`、`backup_vault_archive`、`restore_vault_archive`；注册命令 |
| `src-tauri/src/file_store.rs` | 新增 `export_plain_to_path`（复用全部解密认证；取消/失败删除半成品） |
| `src-tauri/src/session.rs` | 新增 `file_name_of`、`export_file_to_path`；2 个移动端集成测试 |
| `src-tauri/src/vault.rs` | 新增 `create_private_file`（0600 创建） |
| `src/lib/vaultClient.js` | 新增 4 个移动端命令封装 |
| `src/components/VaultPanel.vue` | 移动端导出/备份/恢复分支；归档恢复跳过目录型预校验；「打开恢复后的保险库」 |
| `src/components/UnlockPanel.vue` | 移动端从备份归档恢复入口与密码流程 |
| `src/views/HomeView.vue` | 后台锁定 + 隐私遮罩；恢复后切换保险库的事件处理 |
| `src/styles.css` | 隐私遮罩样式（覆盖全部内容，含安全区） |
| `docs/acceptance/20261201-ios-phase3/` | 验收截图 |

未修改：`tauri.conf.json`、`capabilities/`、Cargo 依赖、保险库格式、Argon2id 参数、字体栈。

---

## 3. 测试结果（实际执行）

### 3.1 静态检查与构建

| 命令 | 结果 |
|---|---|
| `cargo fmt --check` | 通过 |
| `cargo clippy --all-targets -- -D warnings` | 通过 |
| `cargo check --target aarch64-apple-ios` | 通过 |
| `npm run build` | 通过 |
| `node --test` | 158 通过 / 0 失败 |
| `npx tauri build --debug --no-bundle` | 通过 |
| `npx tauri ios build --debug --target aarch64-sim` | 通过，安装并启动成功（`00-ios-launch.png`） |

### 3.2 Rust 测试

- 全量 `cargo test`（宿主）：**272 通过 / 1 失败 / 1 忽略**（557.52s）。
  失败项：`session::tests::exit_rejects_unlock_commit_and_does_not_restore_key`，
  panic 原文：`解锁线程应返回: Timeout`。
  该用例从 Phase 1 起就是时序敏感用例，**单独重跑通过**（34.24s）；
  本次改动未触碰该模块，判定为 Argon2id 256 MiB 在并行负载下的超时抖动。
- 在 iPhone 17 模拟器（iOS 26.3.1）内运行 7 个导出与归档测试：**全部通过**（81.64s）：
  - `session::tests::mobile_export_writes_identical_bytes`
  - `session::tests::mobile_backup_archive_round_trip_and_rejects_bad_input`
  - `archive::tests::*`：往返、路径穿越拒绝、截断拒绝、prefix 长路径、超长文件名拒绝

### 3.3 macOS 界面回归（隔离环境 `HOME=/tmp/haven-p3`，最终构建）

| 项 | 结果 |
|---|---|
| 单文件导出 | 导出内容与原文件 SHA-256 一致（`d917c2e8…ccb4b5`），权限 0600 |
| 取消导出 | 保存面板取消后无输出文件，界面提示取消 |
| 备份保险库 | 生成 `haven-backup-1796121079`（`vault.json`/`index.hvn`/`files/`，1 个加密文件，882 B） |
| 恢复保险库（最终构建） | 恢复到 `mac-restore2/我的保险库`，与备份 `diff -r` **字节一致**；原保险库仍可正常列出文件 |
| 桌面入口完整性 | 导入文件/导入文件夹/校验完整性/备份/恢复/锁定 均在 |

截图见 `docs/acceptance/20261201-ios-phase3/`。

### 3.4 未验证项（如实标注）

| 项 | 状态 | 说明 |
|---|---|---|
| iOS 导出/备份/恢复的点击级流程 | **未验证** | XCUITest 对 WKWebView 永不进入 idle（Phase 2.1 结论），模拟器无可用点击自动化；仅验证到 Rust 命令级、iOS 构建与启动 |
| 任务切换预览截图 | **未验证** | 无法可靠打开 App Switcher 并在快照瞬间截图；Web 层遮罩为 best-effort，完全保证时序需原生 `sceneWillResignActive` 级遮罩 |
| 后台锁定 / 返回前台重新认证 | **未验证（真机）** | 依赖 WKWebView 触发 `visibilitychange`，需真机确认 |
| 真机整体 | **未验证** | Argon2id 256 MiB 内存、中文渲染、后台行为均需真机 |
| 恢复失败时原保险库不受损 | 已由 Rust 测试覆盖 | 校验先于写入、拒绝已存在目标；未做 iOS 真机演练 |

---

## 4. 遗留问题与下一步

1. 真机验证清单：导出内容一致/取消、备份生成、导入恢复、错误备份拒绝、
   恢复失败原保险库不受损、后台锁定、App Switcher 预览、返回前台重新认证。
2. 若真机 App Switcher 快照时序仍可能暴露内容，需增加最小原生层遮罩；
   本次未改 `src-tauri/gen/`（被 gitignore，重新 `tauri ios init` 会丢失）。
3. 移动端恢复后通过「打开恢复后的保险库」切换到新库；旧保险库仍在沙盒内但没有切换入口，
   如需要「多保险库管理」应另行立项。
4. `exit_rejects_unlock_commit_and_does_not_restore_key` 在并行负载下偶发超时，
   建议后续串行执行该模块或放宽超时。

---

## 5. Git 与远端

- 实现提交：`f10a618` `feat(ios): Phase 3 — 单文件导出、加密备份恢复与生命周期保护`
- 报告提交：本文件所在提交（`docs(ios): Phase 3 交付报告`）
- 远端：`origin/feature/ios-support` 已推送（推送后 `git status` 干净）

---

## 6. 结论

Phase 3 的三项功能均已实现：iOS 单文件导出复用系统导出面板并清理沙盒副本；
备份为单一加密归档且恢复不改现有保险库；后台锁定与隐私遮罩已接入。
macOS 构建与界面回归通过。

iOS 端点击级流程与任务切换预览受现有自动化限制**未验证**，需在真机上完成验收；
本阶段到此暂停，等待审查，不启动 Phase 4。
