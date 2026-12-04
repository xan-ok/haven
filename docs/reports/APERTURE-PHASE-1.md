# Haven Aperture · Phase 1 实现与验收

## 实现要点

- **照片**保留按导入时间排列的年月轴和三列网格。搜索、中央导入和筛选进入固定下栏。时间索引、收藏、文件夹管理、单项动作和批量动作继续操作真实保险库。
- **文件**默认用紧凑文件行，目录与文件分区，打开的文件夹显示当前位置折角。样片只复用本次会话已经加载的真实缩略图，每个文件夹最多两张。进入后台、切走或锁定时释放缩略图。原有网格仍可从显示方式切换。
- **共用交互**保留照片、文件、设置三个 iOS Tab。单项更多、长按多选、移动与删除沿用现有业务。搜索留在各页，Files 支持当前文件夹和整个保险库。
- **主题**iOS Photos／Files 的 Haven Original 使用 Ink，Snow 使用 Paper。已有其他内置及导入主题仍可选择。现有 Viewer、Vault Entry 和 macOS 桌面路径维持原交互。
- **导入边界**来源面板支持系统相册和文件，并明示现有导入命令写入保险库根目录。归类使用现有移动操作。从已锁定工作区迟到的选择结果只清理本地选择器副本。清理在 Rust 边界校验规范路径，支持相册缓存的直接子文件，排除越界路径、符号链接和嵌套应用缓存。

## 已执行检查

| 检查 | 结果 |
| --- | --- |
| 前端测试 | `npm test` 168 项通过，含三 Tab 恢复与照片查询在分页前生效。 |
| 前端构建 | `npm run build` 通过。项目为 Vue/JavaScript，构建校验 SFC 和模块接入。现有 PDF.js 的直接 `eval` 告警仍存在。 |
| 连线回归 | 实际 Vue 浏览器运行，使用模拟 Tauri 命令覆盖中央导入、搜索作用域、文件夹缩略图上限、新建和批量移动调用、旧选择器回调仅清理、浅色画布以及桌面入口。 |
| Rust 与桌面 | `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings` 和受限清理回归通过。清理测试包含路径穿越、符号链接、编码路径及缓存子目录保护。macOS Release 构建通过。 |
| Rust 全量 | 313 通过、1 忽略、1 失败。现有 `exit_rejects_unlock_commit_and_does_not_restore_key` 在并行全量运行报 `解锁线程应返回: Timeout`。同一测试以单线程单独复跑通过。 |

## 构建准备

隔离新的 iOS Cargo 目标目录及 Xcode DerivedData，归档旧 Haven 构建目录与静态库副本，重新构建 Rust simulator 目标。生成最终 Vue 静态资源后，重新编译 Haven crate 并确认 Xcode 链接的静态库与新产物一致。保留现有手机和模拟器的数据。专用模拟器以新安装的运行包和现有测试素材生成的加密保险库进行验证。

## iOS 运行验收

使用 iPhone 13 mini 模拟器，iOS 27.2，竖屏视口 375 × 812 pt。以下图片为 XCTest 直接捕获的 1124 × 2436 PNG，界面数据来自含 77 项测试素材的独立加密保险库。运行流程通过主密码解锁、打开和取消导入面板、打开文件夹和返回根目录、选中一项，以及从外观设置切换 Snow。

| 截图 | 主题和状态 |
| --- | --- |
| [照片首页](aperture-phase1-assets/01-photos-ink.png) | Ink，按导入时间排列，显示三列网格及底部任务栏 |
| [文件根目录](aperture-phase1-assets/02-files-ink.png) | Ink，文件夹和文件分区，已加载文件夹样片 |
| [文件夹展开](aperture-phase1-assets/03-folder-ink.png) | Ink，旅途文件夹，当前位置折角及返回路径 |
| [文件多选](aperture-phase1-assets/04-selection-ink.png) | Ink，选中一项，显示移动与更多 |
| [照片浅色](aperture-phase1-assets/05-photos-paper.png) | Paper，同一照片时间轴 |
| [文件浅色](aperture-phase1-assets/06-files-paper.png) | Paper，打开旅途文件夹 |
| [统一导入](aperture-phase1-assets/07-shared-import.png) | Ink，从照片打开来源面板 |

iPhone 真机、VoiceOver 实际朗读、系统最大动态字号和整套原生文件操作仍待设备验收。模拟器本轮覆盖导入面板和选择状态，实际文件导入、批量修改和后台恢复未在这次模拟器流程中执行。现有 macOS 入口通过浏览器连线回归与本机构建，桌面 GUI 未手动操作。
