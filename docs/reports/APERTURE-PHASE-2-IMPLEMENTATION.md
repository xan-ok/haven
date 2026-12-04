# Haven Aperture · Phase 2 实施与验证

基于 `feature/ios-support` 的 `c454257dfcfe4120b7166d0a2c48c51345bbe36e`。范围见 [已评审设计](APERTURE-PHASE-2-DESIGN.md) 和 [Phase 0.6 品牌规范](../design-review/haven-ios-brand-phase-0.6/BRAND-DESIGN-SYSTEM.md)。

## 实施

| 阶段 | 主要改动 |
| --- | --- |
| 2.1 浏览 | 照片保留三列等大格位，月份标题随其分组贴顶，时间索引可以加载目标月份所在的分页。搜索和筛选显示当前条件与清除入口。文件的折角当前位置并入路径，目录和文件分区保留。返回目录恢复查询、可见行、焦点和分页。紧凑行在字号增加时增长，窄屏为文件名让出空间。 |
| 2.2 Viewer | iOS 共用固定深色观看框，独立覆盖的控制条保持媒体尺寸稳定。图片默认等比完整显示，提供点击、双击、平移、翻看、上下滑及等效按钮。Zoom 后可显式打开平移按钮，视频与 PDF 沿用原有控制和渲染器。切换只加载当前项，按来源页已加载的实际顺序切换；关闭时回到来源行。 |
| 2.3 导入 | 系统相册和文件选择器保留。原浏览页按真实进度显示导入和取消，回执注明写入根目录、成功和失败数。结果和移动目标按 Rust 提交后的成功 ID 匹配当前索引，显示实际当前位置。部分失败的成功项仍可打开或移动。 |

Aperture 折角用于选中、当前位置与安全的媒体往返动画。Ink 和 Paper 各有内容面、工具面、文字和强调色，两套主题的 Viewer 都用深色观看面。图片轴判定、边缘让位、缩放平移、长按与双击取消独立测试。媒体、手势和导入结果随当前解锁会话失效。确认删除、移动、收藏、导出及解密操作仍由既有流程处理。

## 修改文件

| 文件 | 用途 |
| --- | --- |
| `src/ios/PhotoHome.vue`、`photoHome.css`、`photoHomeModel.js` | 照片年月定位、条件、分组、格位及查看顺序 |
| `src/ios/FileHome.vue`、`fileHome.css` | 文件夹当前位置、查询范围、紧凑列表和锚点 |
| `src/ios/aperture.css` | Aperture 语义变量、斜切折角和主题工具面 |
| `src/ios/ApertureViewer.vue`、`apertureViewer.css`、`viewerGesture.js` | iOS 观看框、焦点、无障碍等效动作和图片手势 |
| `src/components/VaultPanel.vue` | iOS Viewer 路由、现有媒体与文件操作连线、导入状态及回执 |
| `src/lib/thumbnailController.js`、`tests/thumbnailController.test.mjs` | iOS 写入前暂停队列，等已派发的读取释放读锁，保留已有缩略图。默认桌面队列行为沿用原逻辑。 |
| `tests/photoHomeModel.test.mjs`、`tests/viewerGesture.test.mjs` | 跨分页月份锚点、尺寸、缩放、平移和方向仲裁回归 |

## 自动检查与 macOS 隔离

- `npm test` 173 项通过。生产前端构建成功，继续含已有 PDF.js direct eval 与构建体积告警。项目使用 Vue / JavaScript，生产编译校验模块和 SFC。
- Rust 全量单元测试 314 通过、1 个手动性能基准忽略。Rust fmt、Clippy（拒绝警告）及 macOS Release 编译均通过。
- 浏览器运行真实 Vue 与媒体渲染器，使用替身模拟 Tauri IPC。覆盖窄屏大字号、横屏、切主题、照片定位、文件夹范围搜索、图片手势与焦点、视频播放和切换释放、PDF 渲染和缩放、导入进度、取消指令、部分失败、成功 ID 和移动入口。
- macOS 浏览器入口仍走默认桌面布局、原预览面板和原有导入路径。关闭 iOS 分支不会挂载 Aperture 外壳。没有 Rust、权限、平台配置、依赖、Android 或保险库格式改动。

## 模拟器构建准备

创建独立 iPhone 13 mini 模拟器，iOS 27.2。使用新 Cargo 目标目录和独立 Xcode DerivedData，旧构建不参与 Xcode 链接或安装。首轮编译依赖后清理 Haven 目标并重新嵌入本阶段前端产物。最终阶段独立重新构建前端、Rust 和 Xcode 产物，并校验实际链接静态库。最终模拟器运行包可执行文件 SHA-256 为 `0c97714cea5cec7e77206c1a13acd1dd8c067f5387603581851312c11af4df85`。专用模拟器只装本轮构建并使用独立加密测试库；保留现有手机、模拟器、测试保险库和用户资料。

## iOS 模拟器截图

所有截图来自 iPhone 13 mini 模拟器（iOS 27.2）上运行的本轮应用。竖屏视口为 375 × 812pt，横屏为 812 × 375pt。Viewer 使用固定深色观看面，下表的主题列注明进入预览前的页面主题。PDF 控件窄屏修正重新完整构建并单独复验。早先运行包与最终验收包都从本轮前端产物和 Rust 重新链接。后续迭代收窄 PDF 控件布局，协调缩略图读取与导入、移动，并完善 iOS 移动目标选择。

| 画面 | 视口 | 主题 | 操作状态 |
| --- | --- | --- | --- |
| [01 Photos Ink](aperture-phase2-assets/01-photos-ink.png) | 375 × 812pt | Ink | 三列照片、月份定位、底部任务栏 |
| [02 Files Ink](aperture-phase2-assets/02-files-ink.png) | 375 × 812pt | Ink | 根目录、实际文件夹样片 |
| [03 文件夹](aperture-phase2-assets/03-folder-ink.png) | 375 × 812pt | Ink | 路径中的当前位置折角 |
| [04 多选](aperture-phase2-assets/04-selection-ink.png) | 375 × 812pt | Ink | 选中一项与移动任务栏 |
| [05 Photos Paper](aperture-phase2-assets/05-photos-paper.png) | 375 × 812pt | Paper | 外观切换后返回照片 |
| [06 Files Paper](aperture-phase2-assets/06-files-paper.png) | 375 × 812pt | Paper | 外观切换后回到打开的文件夹 |
| [21 Files 根目录 Paper](aperture-phase2-assets/21-files-root-paper.png) | 375 × 812pt | Paper | 根目录分区与样片 |
| [07 导入来源](aperture-phase2-assets/07-shared-import.png) | 375 × 812pt | Ink | 双来源与写入位置 |
| [16 系统相册](aperture-phase2-assets/16-native-photo-picker.png) | 375 × 812pt | Paper | 原生选择器已呈现 |
| [08 横图](aperture-phase2-assets/08-viewer-wide.png) | 375 × 812pt | Paper | 完整等比与上一项边界 |
| [09 竖图](aperture-phase2-assets/09-viewer-tall.png) | 375 × 812pt | Paper | 通过下一项切换到竖图 |
| [10 放大](aperture-phase2-assets/10-viewer-zoom.png) | 375 × 812pt | Paper | 图片放大、恢复适配及平移入口 |
| [11 长图](aperture-phase2-assets/11-viewer-long.png) | 375 × 812pt | Paper | 通过下一项打开长图 |
| [12 操作面板](aperture-phase2-assets/12-viewer-actions.png) | 375 × 812pt | Paper | 长图操作、返回预览、危险操作独立 |
| [13 视频 Viewer](aperture-phase2-assets/13-viewer-video.png) | 375 × 812pt | Paper | 原生视频控制 |
| [22 视频播放](aperture-phase2-assets/22-video-playback.png) | 375 × 812pt | Paper | 播放进行中和原生进度条 |
| [14 PDF Viewer](aperture-phase2-assets/14-viewer-pdf.png) | 375 × 812pt | Paper | PDF 画布与独立缩放／页码控制 |
| [15 横屏](aperture-phase2-assets/15-landscape.png) | 812 × 375pt | Paper | Photos 三列与底部任务区 |
| [17 导入进度](aperture-phase2-assets/17-import-progress.png) | 375 × 812pt | Paper | 实际导入第 2 / 2 项，显示取消入口 |
| [18 成功回执](aperture-phase2-assets/18-import-success.png) | 375 × 812pt | Paper | 实际导入成功 2 项，写入保险库根目录 |
| [19 本次结果](aperture-phase2-assets/19-import-results.png) | 375 × 812pt | Paper | 展示实际成功登记的两项及当前位置 |
| [20 移动入口](aperture-phase2-assets/20-import-move.png) | 375 × 812pt | Paper | 从真实回执进入移动面板，保留目标选择和确认 |
| [23 移动结果](aperture-phase2-assets/23-import-moved.png) | 375 × 812pt | Paper | 确认移动后，原成功 ID 的当前位置显示为「旅途」 |

第 17 张从同一模拟器实录提取，其余来自 XCTest 屏幕附件。样本来自独立测试保险库与模拟器照片图库。

## 验收边界

- 模拟器实测通过两套主题、Photos 浏览、Files 根目录和文件夹、多选、图片切换和缩放、视频实际播放、PDF 画布和缩放控件、横屏，以及原生相册导入图片与视频。PDF 首次截图发现工具栏可能被画布撑宽，已限制 iOS 文档容器宽度并重建复验。
- 原生相册第一次成功选取时复现了 `VAULT_BUSY`。缩略图请求持有保险库共享读锁，批量导入需要排他写锁。通过 iOS 调用方先暂停并排空已派发的缩略图读取来协调，继续沿用原有 Rust 写入、锁定与清理协议。再次返回同一系统选择器，真实导入两项并显示成功 ID 对应的结果。最终构建再导入一张测试照片，通过 iOS 原生目标控件移动到旅途，回执按实际索引显示新的位置。
- 系统 Files 提供者的真实文件选取、原生部分失败与取消落盘、VoiceOver 逐项朗读、系统最大动态字号和左右手拇指可达性列为统一真机验收项。浏览器已用模拟 IPC 覆盖文件选择器接线、部分失败、取消指令、锁定后迟到的选择器回调和大字号重排。macOS 通过构建和浏览器入口隔离检查，桌面 GUI 交互未执行。
