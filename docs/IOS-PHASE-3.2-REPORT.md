# Haven Phase 3.2 报告：USTAR 归档安全边界修复

**日期**：2026-12-02  
**分支**：`feature/ios-support`  
**范围**：仅归档解包安全边界；未修改导出、生命周期、保险库格式或加密逻辑。

## 1. 修改内容

仅修改 `src-tauri/src/archive.rs` 及其模块内测试，并新增本报告；调用方无需修改。

- 在 `unpack_to` 中增加归档条目数、单文件声明大小、累计文件大小检查；当前条目在检查通过前不会创建或写入。
- 使用 `HashSet<PathBuf>` 记录 `safe_relative` 规范化后的相对路径，重复路径直接返回 `ARCHIVE_INVALID`。
- 普通文件改用 `OpenOptions::create_new(true)` 创建，避免后续条目或大小写不敏感文件系统造成静默覆盖。
- 只接受普通文件（`0` / `b'0'`）和目录（`b'5'`）；符号链接、硬链接、字符/块设备、FIFO 与未知类型均拒绝。
- 不再按未知类型声明的大小分配内存；普通文件 padding 使用固定 512 字节缓冲区。
- 超限返回 `ARCHIVE_LIMIT`，损坏或不支持的类型返回 `ARCHIVE_INVALID`。暂存目录仍由 `restore_vault_archive` 的现有 `remove_dir_all` 路径清理。

## 2. 固定上限及理由

| 限制 | 数值 | 选择理由 |
|---|---:|---|
| 条目数量 | 100,000 | 同时统计文件和目录，为个人保险库保留较大余量，同时限制路径集合与处理时间无限增长。 |
| 单个文件 | 4 GiB | 覆盖常见文档、照片及较大的单个视频，并与现有 USTAR 八进制大小字段兼容。 |
| 解包总大小 | 32 GiB | 允许多个较大文件，同时给恢复暂存写入设置明确磁盘消耗边界。 |

这些是恢复端的防御性上限，不进入 `.havenbak` 或保险库元数据，不新增配置系统。

## 3. 测试与实际结果

### 归档单元测试

执行：`cargo test --lib archive::tests:: -- --test-threads=1`

结果：**10 passed / 0 failed**（15.49s）。

覆盖：

1. 正常目录结构、空文件及文件内容的打包/解包往返。
2. 第 100,001 个条目被拒绝。
3. 超过 4 GiB 的单个文件在读取数据或创建文件前被拒绝。
4. 使用多个均未超过单文件上限的条目累计到 32 GiB 后，再增加 1 字节即被拒绝，失败不改变已记录的总量。
5. `vault.json` 与 `./vault.json` 被识别为重复路径，已有文件内容不被覆盖。
6. 符号链接、硬链接、字符设备、块设备、FIFO 和未知类型均被拒绝；大声明值不触发大缓冲区分配。
7. 原有路径穿越、截断归档、长路径及超长文件名测试继续通过。

测试全部使用临时目录和合成归档，不读取真实保险库或用户文件。

### 静态检查与编译

| 命令 | 结果 |
|---|---|
| `cargo fmt --check` | 通过 |
| `cargo clippy --all-targets -- -D warnings` | 通过 |
| `cargo check --target aarch64-apple-ios` | 通过 |
| `npm run build` | 通过；仅有现存 chunk 大小和 pdf.js `eval` 警告 |
| `npx tauri build --debug --no-bundle` | 通过，生成 `src-tauri/target/debug/haven` |
| `cargo test` | **278 passed / 0 failed / 1 ignored**（181.97s）；忽略项为既有手动 Argon2id 性能基准 |

首次宿主测试未进入测试执行，失败原文为 `ld: multiple errors: tapi error: malformed file`，SDK 提示 `unknown architecture`。原因是默认链接 SDK 指向 Command Line Tools 的 macOS 27.2 SDK；改为仅对验证命令设置 Xcode 自带 macOS 26.2 SDK 后通过，未修改项目配置。

## 4. 备份兼容性

- `.havenbak` 打包格式、文件头布局、保险库格式和加密逻辑均未改变。
- 现有 Haven 生成且处于上述上限内的备份保持兼容。
- 超过上限或包含特殊类型的归档现在会明确拒绝，这是本次有意收紧的解包行为，不是格式版本变更。

## 5. Git 状态

- 实现提交：`a5d43dc` `fix(ios): 加固 USTAR 归档解包安全边界`
- 报告提交：`docs(ios): Phase 3.2 归档安全边界修复报告`
- 远端 HEAD：推送后与本报告提交一致，最终哈希以 `origin/feature/ios-support` 为准
- 工作区：无未提交变更

## 6. 遗留事项

Phase 3.1 中的导出异常终止清理与原生隐私遮罩不在本任务范围内，本次未处理。完成后暂停，等待审查，不启动后续 Phase。
