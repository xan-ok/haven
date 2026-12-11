# Haven iOS · 候选版本验收与发布检查

## 统一真机验收

使用独立测试保险库、测试媒体和备份。正式库及现有备份保留。

| 流程 | 通过条件 |
| --- | --- |
| Viewer | 横向拖动跟手，滑过阈值切换，首尾回弹。下滑淡出后关闭，上滑打开操作，返回保留原位置。播放器和 PDF 滚动优先。 |
| 导航与文件管理 | 四项选中态可辨，搜索定位准确。日期与类型组合在分页前生效，重命名、整理、批量移动和删除后列表一致。 |
| 文档 | 打开含表格及图片的 DOCX、含多工作表的 XLSX、含图片的 PPTX，以及 TXT、Markdown、CSV、JSON、XML、RTF。检查损坏、超限、取消和后台切换。 |
| 导入与备份 | 相册、Files 导入及取消都正常，部分失败可解释。归档非零字节，恢复到独立测试库后核对目录及内容。 |
| 安全 | 普通页面及预览期间按 Home、切应用、锁屏。返回应进入锁定流程，保险库及预览均无闪现。 |
| 适配 | Ink、Paper、横竖屏、最大动态字号与 VoiceOver。触摸后普通按钮不残留键盘轮廓，辅助技术与键盘的焦点仍可用。 |

## App Store Connect 核对

- 展示名 Haven，当前应用版本与构建号 0.1.3，Bundle ID 为 `app.haven.desktop`。上架前由发布者核实名称、Bundle ID 和下一可用构建号。
- 审核路径可从创建本地测试保险库开始，经照片或 Files 导入、搜索、只读预览、完整性校验、加密备份及恢复，见 [Apple 最低功能与审核说明](https://developer.apple.com/app-store/review/guidelines/)。
- 归档公开隐私政策、公开支持页及范围足够的使用与安全说明。以最终上传包和第三方清单为准完成隐私标签、Required Reason API 核查及权限说明。现有本地网络用途描述用于开发服务器，检查发行配置是否保留该描述。见 [Apple 隐私披露要求](https://developer.apple.com/app-store/app-privacy-details/)。
- 保险库包含加密功能，发布者需完成适用的加密出口合规申报。见 [Apple 加密出口合规](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance)。
- 仍需发布者确认的材料包括发布主体和权利信息、隐私政策公开 URL 与生效日期、支持联系方式和 URL、审核联系资料、标准或自订 EULA、发布地区及相应加密申报。

## 构建与安全边界

- 已确认文件系统元数据访问对应 `C617.1`（应用沙盒）与 `3B52.1`（系统选择器授权的文件）。iOS 构建从 `src-tauri/PrivacyInfo.xcprivacy` 复制到 Xcode 应用目标的资源目录，确保签名包根目录存在清单。仍需用最终发行归档复核第三方清单以及导出恢复链路使用的卷信息 API。见 [Apple Required Reason API 清单说明](https://developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api)。
- 文本类文件在 Viewer 内存中读取，单文件上限 2 MiB。自包含的 DOCX、PPTX 经验证后交给系统 Quick Look。XLSX 经同样的校验，以只读表格展示各工作表和缓存单元格值。Office 压缩归档上限 20 MiB，展开验证上限 96 MiB。外部资源、嵌入对象、部分图形附件、受保护或损坏文件会提示受控导出。RTF 优先展示正文，复杂样式和额外编码不保证完整保真。
- Quick Look 所需的 DOCX、PPTX 明文暂存于单次操作的应用专属目录，启用文件保护并排除备份。关闭、锁定或离开前台会触发清理，异常退出残留在下次启动时补扫。系统阅读器缓存由 iOS 管理。
- 保险库保持现有单层文件夹模型，文件支持跨文件夹整理。文件夹互移需要引入父级关系和兼容策略，当前候选仍使用平级目录。
- 第三方许可已随包整理。发布前确认 `vdirs` 的独立 MIT 许可正文及发行归档内全部适用的 SDK 声明。

## 已执行验证

- 前端测试 183/183，Vite 生产构建通过。macOS Rust Release 回归 314 通过、1 忽略，新增 Office 归档校验另通过 3 项，XLSX 解析另通过 2 项。macOS Release 生产构建和 Clippy 通过。
- 使用独立 iPhone 18 Pro Max（iOS 27.2）模拟器及合成测试库。使用专属 Cargo 目标与全新的 DerivedData。资源竞争时复用复制来的第三方依赖缓存，清除 Haven 自身目标后重新编译与链接。安装后比对模拟器 App 可执行文件。未使用真机，未卸载或清理现有测试库。
- Apple 原生候选使用 SDK 27.2，arm64，最低 iOS 15.0，应用与构建版本均为 0.1.3。开发签名安装包供授权设备内部验收。App Store 分发签名及上传留待发布者处理。
- 最终设备候选 IPA 的 SHA-256 为 `8828412eb9f59e661a8507896b60c49f24be42f87026085996f133c897d4f438`。已检查签名、预置描述文件、包内隐私清单及归档完整性。
- 模拟器已验证照片筛选中的自有文件夹选择器、搜索到真实测试文件、CSV 表格、设置页备份入口，以及 Viewer 左右切换、上划操作和下滑关闭。
- Word 和 PowerPoint 的合成文档已实际渲染，包含文字和图片。关闭后回到列表，应用专属明文暂存文件计数为 0。相同系统预览对测试 XLSX 只显示白页，因此 XLSX 改用 Haven 表格，可切换工作表并查看真实及缓存单元格值。图表、Excel 格式和公式重算不属于此阅读实现。
- 真机仍需核对后台与锁屏、原生遮罩、预览中断和异常退出后的清理，并完成专用保险库的导入、备份与恢复往返。
- 最终构建的 XLSX 冒烟测试通过，核对 Overview 与 Second 两张工作表、数值 42 与 17、切换后列表和关闭返回。截图取自 iPhone 18 Pro Max 模拟器，iOS 27.2，Ink，440 × 956 pt。[第二张工作表](haven-ios-rc-assets/xlsx-second-sheet.png)
