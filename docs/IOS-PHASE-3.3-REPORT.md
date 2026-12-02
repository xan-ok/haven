# Haven Phase 3.3 报告：iOS 导出临时明文安全清理

**日期**：2026-12-02  
**分支**：`feature/ios-support`  
**范围**：移动端导出暂存目录、正常清理、启动补偿清理及删除边界；未修改 USTAR、加密、密钥或生命周期逻辑。

## 1. 修改内容与文件

| 文件 | 修改 |
|---|---|
| `src-tauri/src/mobile_export.rs`（新增） | 专用目录、随机操作 ID、正常删除、启动清理及 7 项单元测试 |
| `src-tauri/src/lib.rs` | 导出/备份写入专用目录；准备失败立即回收；启动接入补偿清理 |
| `src/lib/vaultClient.js` | 删除接口改传 `operationId`；iOS 保存面板改传插件实际读取的 `fileName` |
| `src/components/VaultPanel.vue` | 保留 `finally`，按 `operationId` 清理；向系统面板传 `dialogPath` |
| `docs/IOS-PHASE-3.3-REPORT.md` | 本报告 |

未修改 `archive.rs`、`file_store.rs`、`session.rs`、`vault.rs`、依赖或 Tauri 权限。

## 2. 临时目录的实际位置

```text
<应用私有 Documents>/mobile-exports/<16 位小写十六进制操作 ID>/<净化后的文件名>
```

- 不再把导出明文放在 Documents 根目录。
- 操作 ID 由 Rust 复用 `vault::random_suffix()` 的操作系统 CSPRNG 生成；每次导出使用独立目录，冲突时重试且不覆盖。
- 专用根目录和操作目录以 0700 创建；明文仍由现有 `export_plain_to_path` 以 0600 创建。
- 加密备份归档也使用同一受控导出目录，避免继续依赖旧的任意路径删除接口。
- iOS 插件源码确认 `save` 使用 `fileName` 从 Documents 定位源文件。前端现传 `mobile-exports/<操作ID>/<文件名>`；桌面仍使用原 `defaultPath`。

## 3. 启动清理执行时机与范围

- 在 Tauri `setup` 中、`AppState::bootstrap` 之前执行，仅编译进移动端启动路径。
- 只遍历 `Documents/mobile-exports` 的直接子项，不扫描 Documents、Downloads 或其他用户目录。
- 删除上次运行遗留的操作目录及专用根目录内的中断临时文件，保留专用根目录本身。
- 根目录若是符号链接则拒绝清理；子项若是符号链接，只删除链接本身，不跟随目标。目录递归删除使用不跟随符号链接的 `std::fs::remove_dir_all`。
- 清理失败仅记录稳定错误码，不记录路径、文件名或明文，也不扩大删除范围。

## 4. 删除接口与正常清理

`discard_mobile_export` 现在只接受 Rust 生成的操作 ID：

1. ID 必须恰好是 16 位小写十六进制，不接受路径、分隔符或 `..`。
2. 使用 `symlink_metadata` 检查专用根目录和操作目录，根目录或操作目录为符号链接时拒绝。
3. 删除前规范化两个路径，并要求操作目录的直接父目录就是规范化后的专用根目录。
4. 只删除该操作目录；目标不存在时按已清理幂等返回。

正常导出、用户取消和面板/导出失败仍由前端 `finally` 调用清理；准备阶段失败则由 Rust 命令直接回收本次目录。启动清理只作为异常终止后的补偿。

## 5. 测试与实际结果

### 新增单元测试

执行：`cargo test --lib mobile_export::tests:: -- --test-threads=1`  
结果：**7 passed / 0 failed**（0.01s），全部使用临时目录和合成文件。

覆盖：

1. 正常创建专用操作目录及临时文件。
2. 正常导出后的操作目录删除。
3. 取消/重复清理幂等。
4. 失败半成品随正常清理删除。
5. 模拟异常退出后，启动清理删除遗留文件和目录。
6. 启动清理保留专用目录之外的普通文件。
7. 删除接口拒绝目录穿越、绝对/越界形式和非法 ID。
8. 删除接口拒绝符号链接，链接目标保持不变。
9. 启动清理不跟随符号链接；不同导出操作互不影响。

### 构建与回归

| 命令 | 结果 |
|---|---|
| `cargo fmt --check` | 通过 |
| `cargo clippy --all-targets -- -D warnings` | 通过 |
| `cargo check --target aarch64-apple-ios` | 通过 |
| 全量 `cargo test` | **285 passed / 0 failed / 1 ignored**（185.58s）；忽略项为既有手动 Argon2id 基准 |
| `node --test` | **158 passed / 0 failed** |
| `npm run build` | 通过；仅有现存 chunk 大小和 pdf.js `eval` 警告 |
| `npx tauri build --debug --no-bundle` | 通过，生成 `src-tauri/target/debug/haven` |

过程中 Clippy 曾报告 `function cleanup_stale_operations is never used`，因为启动调用仅属于移动端；已用 `#[cfg(any(mobile, test))]` 明确编译边界，复查通过。

**未验证边界**：没有声称完成 iOS 系统面板的点击级真机/模拟器验收；嵌套 `fileName` 的实际面板行为仍需在设备流程中确认。本次验证覆盖 Rust 路径与清理逻辑、iOS 编译及 macOS 构建/测试。

## 6. 兼容性

- 不修改保险库格式、备份归档格式、加密算法、密钥管理或 Argon2id 参数。
- 修改的是移动端内部 IPC 字段和临时文件位置，不涉及既有保险库或备份文件的读取兼容性。
- 桌面导出暂存与原子提交实现未改动。

## 7. Git 状态

- 实现提交：`4345111` `fix(ios): 清理导出临时明文并收紧删除边界`
- 报告提交：`docs(ios): Phase 3.3 导出临时明文清理报告`
- 远端 HEAD：推送后与本报告提交一致，最终哈希以 `origin/feature/ios-support` 为准
- 工作区：无未提交变更

## 8. 遗留事项

Phase 3.1 的原生隐私遮罩不在本任务范围内，本次未处理。完成后暂停，等待审查，不启动 Phase 3.4 或 Phase 4。
