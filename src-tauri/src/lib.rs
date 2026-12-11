mod archive;
mod backup;
mod export_staging;
mod export_txn;
mod file_store;
#[cfg(target_os = "ios")]
mod ios_document_preview;
mod ios_privacy;
mod mobile_export;
#[cfg(any(target_os = "ios", test))]
mod office_package;
mod restore;
mod session;
mod theme_store;
mod vault;
#[cfg(any(target_os = "ios", test))]
mod workbook_preview;

use std::path::PathBuf;
use std::time::Duration;

use backup::BackupSummary;
use file_store::{
    DeletedFile, ExportedFile, FileListItem, FolderItem, ImportSummary, VerifyReport,
};
use restore::RestoreSummary;
use serde::Serialize;
use session::{AppState, ExitPhase, VaultStatus};
use tauri::{Emitter, Manager};
use theme_store::ThemeError;
use vault::VaultError;

const IMPORT_PROGRESS_EVENT: &str = "haven://import-progress";
const BACKUP_PROGRESS_EVENT: &str = "haven://backup-progress";
const RESTORE_PROGRESS_EVENT: &str = "haven://restore-progress";

#[tauri::command]
fn vault_status(state: tauri::State<'_, AppState>) -> VaultStatus {
    state.status()
}

/// 平台能力信息。移动端没有可用的目录选择器，前端据此改用应用沙盒路径。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlatformInfo {
    mobile: bool,
    os: &'static str,
    app_data_dir: String,
    document_dir: String,
}

#[tauri::command]
fn platform_info(app: tauri::AppHandle) -> Result<PlatformInfo, VaultError> {
    let app_data_dir = app.path().app_data_dir().map_err(|_| VaultError::disk())?;
    let document_dir = app.path().document_dir().map_err(|_| VaultError::disk())?;
    Ok(PlatformInfo {
        mobile: cfg!(mobile),
        os: std::env::consts::OS,
        app_data_dir: app_data_dir.to_string_lossy().into_owned(),
        document_dir: document_dir.to_string_lossy().into_owned(),
    })
}

/// iOS 文件选择器以 `asCopy` 方式把所选文件复制进应用沙盒临时目录。
///
/// 导入结束后清理沙盒临时目录或 Inbox 中的副本。
/// PHPicker 还会将副本直接写入 Library/Caches，那里只允许清理直接子文件。
#[cfg(mobile)]
fn cleanup_picked_copies(app: &tauri::AppHandle, paths: &[String]) {
    let mut roots = vec![std::env::temp_dir()];
    if let Ok(documents) = app.path().document_dir() {
        roots.push(documents.join("Inbox"));
    }
    #[cfg(target_os = "ios")]
    let picker_cache = app.path().cache_dir().ok();
    #[cfg(not(target_os = "ios"))]
    let picker_cache: Option<PathBuf> = None;
    cleanup_copies_inside(paths, &roots, picker_cache.as_deref());
}

/// 移动端导出结果：文件已解密写入应用沙盒，交给系统导出面板后需删除。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MobileExportFile {
    operation_id: String,
    name: String,
    dialog_path: String,
    size: u64,
}

/// 生成不与已有文件冲突的文件名。
fn unique_name(dir: &std::path::Path, name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|ch| {
            if ch == '/' || ch == '\\' || ch == ':' {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let candidate = if safe.trim().is_empty() {
        "haven-export".to_string()
    } else {
        safe
    };
    if !dir.join(&candidate).exists() {
        return candidate;
    }
    let (stem, ext) = match candidate.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (candidate.clone(), String::new()),
    };
    for index in 1..1000 {
        let next = format!("{stem} ({index}){ext}");
        if !dir.join(&next).exists() {
            return next;
        }
    }
    format!(
        "{stem}-{}{ext}",
        vault::random_suffix().unwrap_or_else(|_| "copy".to_string())
    )
}

/// 把保险库中的单个文件解密到 `Documents/mobile-exports/<操作 ID>/`，供系统导出。
///
/// 只用于移动端：iOS 无法在用户选定位置旁创建同卷暂存目录，因此改由系统导出面板
/// 复制沙盒内的文件。调用方导出结束（含取消）后必须按操作 ID 调用清理命令。
#[tauri::command]
async fn prepare_mobile_export(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<MobileExportFile, VaultError> {
    let state = state.inner().clone();
    let documents = app.path().document_dir().map_err(|_| VaultError::disk())?;
    tauri::async_runtime::spawn_blocking(move || {
        let operation = mobile_export::create_operation(&documents)?;
        let outcome = (|| {
            let index_name = state.file_name_of(&id)?;
            let name = unique_name(&operation.directory, &index_name);
            let dialog_path = operation.dialog_path(&name);
            let target = operation.directory.join(&name);
            let exported = state.export_file_to_path(id, target)?;
            Ok(MobileExportFile {
                operation_id: operation.id.clone(),
                name,
                dialog_path,
                size: exported.size,
            })
        })();
        if outcome.is_err() {
            let _ = mobile_export::discard_operation(&documents, &operation.id);
        }
        outcome
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// 按 Rust 生成的操作 ID 删除一次移动端导出的专用暂存目录。
#[tauri::command]
fn discard_mobile_export(app: tauri::AppHandle, operation_id: String) -> Result<(), VaultError> {
    let documents = app.path().document_dir().map_err(|_| VaultError::disk())?;
    mobile_export::discard_operation(&documents, &operation_id)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupArchive {
    operation_id: String,
    name: String,
    dialog_path: String,
    size: u64,
    file_count: u64,
}

/// 移动端备份：先按现有逻辑复制加密数据到缓存目录，再打成单一归档文件，
/// 放入专用导出目录交给系统面板。归档内容全是已加密数据，不涉及新加密格式。
#[tauri::command]
async fn backup_vault_archive(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<BackupArchive, VaultError> {
    let state = state.inner().clone();
    let documents = app.path().document_dir().map_err(|_| VaultError::disk())?;
    let cache = app.path().app_cache_dir().map_err(|_| VaultError::disk())?;
    tauri::async_runtime::spawn_blocking(move || {
        let staging = cache.join(format!(
            "backup-{}",
            vault::random_suffix().unwrap_or_else(|_| "tmp".to_string())
        ));
        std::fs::create_dir_all(&staging).map_err(|_| VaultError::disk())?;
        let operation = match mobile_export::create_operation(&documents) {
            Ok(operation) => operation,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(error);
            }
        };
        let outcome = (|| {
            let summary = state.backup_vault(staging.clone(), &|_| {})?;
            let backup_dir = PathBuf::from(&summary.destination);
            let name = format!("Haven-备份-{}.havenbak", vault::unix_now()?);
            let dialog_path = operation.dialog_path(&name);
            let target = operation.directory.join(&name);
            let mut file = vault::create_private_file(&target)?;
            archive::pack_dir(&backup_dir, &mut file)?;
            file.sync_all().map_err(|_| VaultError::disk())?;
            let size = file.metadata().map_err(|_| VaultError::disk())?.len();
            if size == 0 {
                return Err(archive::archive_invalid());
            }
            operation.mark_backup_ready()?;
            Ok(BackupArchive {
                operation_id: operation.id.clone(),
                name,
                dialog_path,
                size,
                file_count: summary.file_count,
            })
        })();
        let _ = std::fs::remove_dir_all(&staging);
        if outcome.is_err() {
            let _ = mobile_export::discard_operation(&documents, &operation.id);
        }
        outcome
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// Pass the full Documents-relative staged path through the Rust dialog builder.
/// The JavaScript save command neither accepts fileName nor preserves a nested
/// path in defaultPath on mobile.
#[cfg(target_os = "ios")]
#[tauri::command]
async fn save_mobile_backup_archive(
    app: tauri::AppHandle,
    operation_id: String,
) -> Result<Option<u64>, VaultError> {
    use tauri_plugin_dialog::DialogExt;

    let documents = app.path().document_dir().map_err(|_| VaultError::disk())?;
    tauri::async_runtime::spawn_blocking(move || {
        let (dialog_path, expected_bytes) =
            mobile_export::prepared_backup(&documents, &operation_id)?;
        let Some(destination) = app
            .dialog()
            .file()
            .set_title("保存加密备份")
            .set_file_name(dialog_path)
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let destination = destination
            .into_path()
            .map_err(|_| mobile_export::unconfirmed_backup())?;
        mobile_export::confirm_saved_backup(&documents, &destination, expected_bytes).map(Some)
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// Export callback URLs from third-party providers can be non-readable by
/// design. The user can grant read access to the saved file as a sandbox copy.
#[cfg(target_os = "ios")]
#[tauri::command]
async fn confirm_mobile_backup_archive(
    app: tauri::AppHandle,
    operation_id: String,
) -> Result<Option<u64>, VaultError> {
    use tauri_plugin_dialog::{DialogExt, FileAccessMode, PickerMode};

    let documents = app.path().document_dir().map_err(|_| VaultError::disk())?;
    tauri::async_runtime::spawn_blocking(move || {
        mobile_export::prepared_backup(&documents, &operation_id)?;
        let dialog = app.dialog();
        let Some(picked) = dialog
            .file()
            .set_title("选择刚保存的备份归档")
            .set_picker_mode(PickerMode::Document)
            .set_file_access_mode(FileAccessMode::Copy)
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let picked = picked
            .into_path()
            .map_err(|_| mobile_export::unconfirmed_backup())?;
        let result = mobile_export::confirm_reselected_backup(&documents, &operation_id, &picked);
        if let Some(picked) = picked.to_str() {
            cleanup_picked_copies(&app, &[picked.to_owned()]);
        }
        result.map(Some)
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// 移动端恢复：解包归档 → 校验主密码 → 复用现有恢复流程写入新位置。
/// 任何一步失败都不会触碰现有保险库（恢复只写目标目录，且校验先于写入）。
///
/// 移动端现有保险库固定在应用数据目录下的 `我的保险库`，直接恢复到该目录必然
/// 因同名目录已存在而失败。因此恢复写入一个新的独立父目录，成功后由界面切换
/// 到该保险库；原保险库与原备份都保持不变。
#[tauri::command]
async fn restore_vault_archive(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    archive_path: String,
    password: String,
) -> Result<RestoreSummary, VaultError> {
    let state = state.inner().clone();
    let app_data = app.path().app_data_dir().map_err(|_| VaultError::disk())?;
    tauri::async_runtime::spawn_blocking(move || {
        let source = PathBuf::from(&archive_path);
        // Preserve literal '%' characters in an already decoded picker path.
        #[cfg(target_os = "ios")]
        let source = if source.is_absolute() {
            source
        } else {
            let normalized = file_store::normalize_input_path(&archive_path);
            if !normalized.is_absolute() {
                return Err(archive::archive_invalid());
            }
            normalized
        };
        let mut file = archive::open_for_restore(&source)?;
        let unpack_dir = app_data.join(format!(
            ".restore-{}",
            vault::random_suffix().unwrap_or_else(|_| "tmp".to_string())
        ));
        std::fs::create_dir_all(&unpack_dir).map_err(|_| VaultError::disk())?;
        let outcome = (|| {
            archive::unpack_to(&mut file, &unpack_dir)?;
            state.verify_backup_password(unpack_dir.clone(), password.clone())?;
            let target_parent = app_data.join(format!(
                "Restored-{}-{}",
                vault::unix_now()?,
                vault::random_suffix().unwrap_or_else(|_| "tmp".to_string())
            ));
            std::fs::create_dir(&target_parent).map_err(|_| VaultError::disk())?;
            let result =
                state.restore_vault(unpack_dir.clone(), target_parent.clone(), password, &|_| {});
            if result.is_err() {
                // 恢复事务自身不会留下半成品；这里只清理为本次恢复新建的空父目录。
                let _ = std::fs::remove_dir_all(&target_parent);
            }
            result
        })();
        let _ = std::fs::remove_dir_all(&unpack_dir);
        outcome
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// Resolve both roots and candidates before enforcing sandbox containment.
#[cfg(any(mobile, test))]
fn cleanup_copies_inside(
    paths: &[String],
    roots: &[PathBuf],
    picker_cache: Option<&std::path::Path>,
) {
    let roots: Vec<_> = roots
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .collect();
    let picker_cache = picker_cache.and_then(|root| root.canonicalize().ok());
    for raw in paths {
        let path = if raw.starts_with("file://") {
            file_store::normalize_input_path(raw)
        } else {
            PathBuf::from(raw)
        };
        if !path.is_absolute()
            || path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
            || !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
        {
            continue;
        }
        let Ok(resolved) = path.canonicalize() else {
            continue;
        };
        if roots.iter().any(|root| resolved.starts_with(root))
            || picker_cache
                .as_deref()
                .is_some_and(|root| resolved.parent() == Some(root))
        {
            let _ = std::fs::remove_file(resolved);
        }
    }
}

#[cfg(desktop)]
fn cleanup_picked_copies(_app: &tauri::AppHandle, _paths: &[String]) {}

#[tauri::command]
async fn create_vault(
    state: tauri::State<'_, AppState>,
    parent_dir: String,
    password: String,
) -> Result<VaultStatus, VaultError> {
    let state = state.inner().clone();
    #[cfg(target_os = "ios")]
    let ticket = ios_privacy::session_change_ticket();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "ios")]
        {
            state.create_vault_checked(PathBuf::from(parent_dir), password, || {
                ticket.is_some() && ios_privacy::session_change_ticket() == ticket
            })
        }
        #[cfg(not(target_os = "ios"))]
        state.create_vault(PathBuf::from(parent_dir), password)
    })
    .await
    .map_err(|_| VaultError::internal())?
}

#[tauri::command]
fn open_vault(state: tauri::State<'_, AppState>, dir: String) -> Result<VaultStatus, VaultError> {
    #[cfg(target_os = "ios")]
    ios_privacy::session_change_ticket().ok_or_else(VaultError::lock_busy)?;
    state.open_vault(PathBuf::from(dir))
}

#[tauri::command]
async fn unlock_vault(
    state: tauri::State<'_, AppState>,
    password: String,
) -> Result<VaultStatus, VaultError> {
    let state = state.inner().clone();
    #[cfg(target_os = "ios")]
    let ticket = ios_privacy::session_change_ticket();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "ios")]
        {
            state.unlock_vault_checked(password, || {
                ticket.is_some() && ios_privacy::session_change_ticket() == ticket
            })
        }
        #[cfg(not(target_os = "ios"))]
        state.unlock_vault(password)
    })
    .await
    .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn lock_vault(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> Result<VaultStatus, VaultError> {
    // 锁定需要等待进行中的任务退出，放到阻塞线程执行，避免占用主线程
    // （导入任务通过主线程派发进度事件，阻塞主线程会与锁定相互等待）。
    let state = state.inner().clone();
    #[cfg(target_os = "ios")]
    {
        ios_document_preview::reserve();
        let _ = app.run_on_main_thread(ios_document_preview::close);
    }
    let result = tauri::async_runtime::spawn_blocking(move || state.lock())
        .await
        .map_err(|_| VaultError::internal())?;
    #[cfg(not(target_os = "ios"))]
    let _ = app;
    result
}

/// 前端已经呈现正确界面后，才允许移除 iOS 原生遮罩。
/// 是否锁定由原生生命周期决定，这里不再强制锁定；代际校验防止旧请求撤掉新遮罩。
#[tauri::command]
async fn dismiss_mobile_privacy_cover(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    expected: u64,
    rendered_state: String,
    page_id: String,
) -> Result<bool, VaultError> {
    #[cfg(target_os = "ios")]
    {
        if window.label() != "main" || page_id.len() != 32 {
            return Ok(false);
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = sender.send(ios_privacy::dismiss_if_current(
                expected,
                &rendered_state,
                &page_id,
            ));
        })
        .map_err(|_| VaultError::internal())?;
        tauri::async_runtime::spawn_blocking(move || receiver.recv())
            .await
            .map_err(|_| VaultError::internal())?
            .map_err(|_| VaultError::internal())
    }

    #[cfg(not(target_os = "ios"))]
    {
        let _ = (app, window, expected, rendered_state, page_id);
        Ok(true)
    }
}

/// Web visibilitychange 回退路径在恢复开始时获取当前原生代际。
#[tauri::command]
async fn mobile_privacy_generation(
    window: tauri::WebviewWindow,
    page_id: String,
) -> Result<u64, VaultError> {
    #[cfg(target_os = "ios")]
    {
        if window.label() != "main" || page_id.len() != 32 {
            return Ok(0);
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        window
            .run_on_main_thread(move || {
                let _ = sender.send(ios_privacy::generation(&page_id));
            })
            .map_err(|_| VaultError::internal())?;
        tauri::async_runtime::spawn_blocking(move || receiver.recv())
            .await
            .map_err(|_| VaultError::internal())?
            .map_err(|_| VaultError::internal())
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (window, page_id);
        Ok(0)
    }
}

#[tauri::command]
async fn import_files(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    paths: Vec<String>,
) -> Result<ImportSummary, VaultError> {
    let state = state.inner().clone();
    let cleanup_handle = app.clone();
    let cleanup_paths = paths.clone();
    #[cfg(target_os = "ios")]
    let ticket = ios_privacy::session_change_ticket();
    let result = tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "ios")]
        if ticket.is_none() || ios_privacy::session_change_ticket() != ticket {
            return Err(VaultError::lock_busy());
        }
        state.import_files(paths, &|progress| {
            // 事件只包含当前文件名与阶段，用于真实进度展示，不写入日志。
            let _ = app.emit(IMPORT_PROGRESS_EVENT, progress);
        })
    })
    .await;
    // 成功、失败与取消都清理选择器产生的沙盒副本；桌面端为空操作。
    cleanup_picked_copies(&cleanup_handle, &cleanup_paths);
    result.map_err(|_| VaultError::internal())?
}

/// A picker can return after its iOS workspace has been locked and unmounted.
/// Dispose of its sandbox copies without attempting an import in a new session.
#[tauri::command]
async fn discard_mobile_import_copies(
    app: tauri::AppHandle,
    paths: Vec<String>,
) -> Result<(), VaultError> {
    #[cfg(target_os = "ios")]
    tauri::async_runtime::spawn_blocking(move || cleanup_picked_copies(&app, &paths))
        .await
        .map_err(|_| VaultError::internal())?;
    #[cfg(not(target_os = "ios"))]
    let _ = (app, paths);
    Ok(())
}

#[tauri::command]
fn cancel_import(state: tauri::State<'_, AppState>) {
    state.request_cancel();
}

#[tauri::command]
async fn list_files(state: tauri::State<'_, AppState>) -> Result<Vec<FileListItem>, VaultError> {
    // 索引解密与 JSON 解析可能较大，放到阻塞线程，避免占用主线程。
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.list_files())
        .await
        .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn verify_files(state: tauri::State<'_, AppState>) -> Result<VerifyReport, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.verify_files())
        .await
        .map_err(|_| VaultError::internal())?
}

/// FR-44：备份只复制加密数据，进度事件不含文件名或任何明文内容。
#[tauri::command]
async fn backup_vault(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    target_dir: String,
) -> Result<BackupSummary, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.backup_vault(PathBuf::from(target_dir), &|progress| {
            let _ = app.emit(BACKUP_PROGRESS_EVENT, progress);
        })
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// FR-46：验证备份目录的主密码；只读操作，不创建任何目录或文件。
#[tauri::command]
async fn verify_backup_password(
    state: tauri::State<'_, AppState>,
    backup_dir: String,
    password: String,
) -> Result<(), VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.verify_backup_password(PathBuf::from(backup_dir), password)
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// FR-45/FR-46：恢复只复制备份中的加密数据；进度事件不含文件名或任何明文内容。
/// 密码只经内存传给备份自身的验证逻辑，不落盘、不写日志。
#[tauri::command]
async fn restore_vault(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    backup_dir: String,
    target_dir: String,
    password: String,
) -> Result<RestoreSummary, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.restore_vault(
            PathBuf::from(backup_dir),
            PathBuf::from(target_dir),
            password,
            &|progress| {
                let _ = app.emit(RESTORE_PROGRESS_EVENT, progress);
            },
        )
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// 返回原始字节而不是 JSON 数组，避免大图片经 JSON 序列化的额外内存与开销。
#[tauri::command]
async fn preview_image(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<tauri::ipc::Response, VaultError> {
    let state = state.inner().clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || state.preview_image(id))
        .await
        .map_err(|_| VaultError::internal())??;
    Ok(tauri::ipc::Response::new(bytes))
}

/// FR-34：与图片预览一致，返回原始字节，避免大 PDF 经 JSON 序列化。
#[tauri::command]
async fn preview_pdf(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<tauri::ipc::Response, VaultError> {
    let state = state.inner().clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || state.preview_pdf(id))
        .await
        .map_err(|_| VaultError::internal())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn preview_video(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<tauri::ipc::Response, VaultError> {
    let state = state.inner().clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || state.preview_video(id))
        .await
        .map_err(|_| VaultError::internal())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn preview_document(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<tauri::ipc::Response, VaultError> {
    #[cfg(target_os = "ios")]
    {
        let lease = ios_privacy::session_change_ticket().ok_or_else(VaultError::not_unlocked)?;
        let epoch = state.unlock_epoch();
        let work = state.inner().clone();
        let mut bytes = tauri::async_runtime::spawn_blocking(move || work.preview_document(id, false, |bytes, _| Ok(bytes)))
            .await
            .map_err(|_| VaultError::internal())??;
        state.with_ios_privacy_status(|current_epoch, status| {
            if status != "unlocked" || epoch != current_epoch
                || ios_privacy::session_change_ticket() != Some(lease)
            {
                return Err(VaultError::not_unlocked());
            }
            Ok(tauri::ipc::Response::new(std::mem::take(&mut *bytes)))
        }).ok_or_else(VaultError::lock_busy)?
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (state, id);
        Err(VaultError::new("PREVIEW_UNSUPPORTED", "此平台暂不支持文档预览。"))
    }
}

#[tauri::command]
async fn preview_workbook(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<serde_json::Value, VaultError> {
    #[cfg(target_os = "ios")]
    {
        let lease = ios_privacy::session_change_ticket().ok_or_else(VaultError::not_unlocked)?;
        let epoch = state.unlock_epoch();
        let work = state.inner().clone();
        let workbook = tauri::async_runtime::spawn_blocking(move || {
            work.preview_document(id, true, |bytes, suffix| {
                if suffix != "xlsx" {
                    return Err(VaultError::new("PREVIEW_UNSUPPORTED", "此文件不是 Excel 工作簿。"));
                }
                workbook_preview::preview(&bytes)
            })
        })
        .await
        .map_err(|_| VaultError::internal())??;
        state.with_ios_privacy_status(|current_epoch, status| {
            if status != "unlocked" || epoch != current_epoch
                || ios_privacy::session_change_ticket() != Some(lease)
            {
                return Err(VaultError::not_unlocked());
            }
            serde_json::to_value(workbook).map_err(|_| VaultError::internal())
        }).ok_or_else(VaultError::lock_busy)?
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (state, id);
        Err(VaultError::new("PREVIEW_UNSUPPORTED", "此平台暂不支持工作簿预览。"))
    }
}

#[tauri::command]
async fn preview_office_document(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), VaultError> {
    #[cfg(target_os = "ios")]
    {
        if window.label() != "main" {
            return Err(VaultError::not_unlocked());
        }
        let lease = ios_privacy::session_change_ticket().ok_or_else(VaultError::not_unlocked)?;
        let epoch = state.unlock_epoch();
        let request = ios_document_preview::reserve();
        let work = state.inner().clone();
        let staged = tauri::async_runtime::spawn_blocking(move || {
            work.preview_document(id, true, |bytes, suffix| {
                if suffix == "xlsx" {
                    return Err(VaultError::new("PREVIEW_UNSUPPORTED", "请在 Haven 中查看工作表。"));
                }
                office_package::validate_package(&bytes, suffix)?;
                if !ios_document_preview::is_current(request)
                    || ios_privacy::session_change_ticket() != Some(lease)
                    || work.unlock_epoch() != epoch
                {
                    return Err(VaultError::new("PREVIEW_CANCELLED", "预览已取消。"));
                }
                ios_document_preview::StagedPreview::new(&bytes, suffix).ok_or_else(VaultError::disk)
            })
        })
        .await
        .map_err(|_| VaultError::internal())??;
        let (send, mut receive) = tauri::async_runtime::channel(1);
        let state = state.inner().clone();
        window
            .with_webview(move |platform| {
                let result = state.with_ios_privacy_status(|current_epoch, status| {
                    if !ios_document_preview::is_current(request) {
                        return Err(VaultError::new("PREVIEW_CANCELLED", "预览已取消。"));
                    }
                    if status != "unlocked" || epoch != current_epoch
                        || ios_privacy::session_change_ticket() != Some(lease)
                    {
                        return Err(VaultError::not_unlocked());
                    }
                    if staged.present(platform) {
                        Ok(())
                    } else {
                        Err(VaultError::new("PREVIEW_FAILED", "暂时无法打开系统预览。可以重试或导出文件。"))
                    }
                });
                let _ = send.try_send(result.unwrap_or_else(|| Err(VaultError::lock_busy())));
            })
            .map_err(|_| VaultError::internal())?;
        receive.recv().await.ok_or_else(VaultError::internal)?
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (window, state, id);
        Err(VaultError::new("PREVIEW_UNSUPPORTED", "此平台暂不支持 Office 预览。"))
    }
}

#[tauri::command]
fn close_office_preview(app: tauri::AppHandle) -> Result<(), VaultError> {
    #[cfg(target_os = "ios")]
    {
        ios_document_preview::reserve();
        app.run_on_main_thread(ios_document_preview::close).map_err(|_| VaultError::internal())
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = app;
        Ok(())
    }
}

#[tauri::command]
async fn preview_thumbnail(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<tauri::ipc::Response, VaultError> {
    let state = state.inner().clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || state.preview_thumbnail(id))
        .await
        .map_err(|_| VaultError::internal())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn delete_file(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<DeletedFile, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.delete_file(id))
        .await
        .map_err(|_| VaultError::internal())?
}

/// FR-32：只修改索引中的显示名称，不移动或重新加密密文。
#[tauri::command]
async fn set_favorite(
    state: tauri::State<'_, AppState>,
    id: String,
    favorite: bool,
) -> Result<FileListItem, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.set_favorite(id, favorite))
        .await
        .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn rename_file(
    state: tauri::State<'_, AppState>,
    id: String,
    name: String,
) -> Result<FileListItem, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.rename_file(id, name))
        .await
        .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn list_folders(state: tauri::State<'_, AppState>) -> Result<Vec<FolderItem>, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.list_folders())
        .await
        .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn create_folder(
    state: tauri::State<'_, AppState>,
    name: String,
) -> Result<FolderItem, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.create_folder(name))
        .await
        .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn rename_folder(
    state: tauri::State<'_, AppState>,
    id: String,
    name: String,
) -> Result<FolderItem, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.rename_folder(id, name))
        .await
        .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn delete_folder(state: tauri::State<'_, AppState>, id: String) -> Result<(), VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.delete_folder(id))
        .await
        .map_err(|_| VaultError::internal())?
}

#[tauri::command]
async fn move_files(
    state: tauri::State<'_, AppState>,
    ids: Vec<String>,
    folder_id: Option<String>,
) -> Result<Vec<FileListItem>, VaultError> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.move_files(ids, folder_id))
        .await
        .map_err(|_| VaultError::internal())?
}

/// 应用自身的配置/数据/缓存目录：任何情况下都不得把导出明文写入其中。
fn app_protected_dirs(app: &tauri::AppHandle) -> Vec<PathBuf> {
    let resolver = app.path();
    [
        resolver.app_config_dir(),
        resolver.app_data_dir(),
        resolver.app_cache_dir(),
        resolver.app_local_data_dir(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// 导出单个文件到用户通过系统保存对话框选定的路径。
///
/// 返回值只有名称与大小；明文由 Rust 直接写入目标目录，不经过 IPC。
#[tauri::command]
async fn export_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    target_path: String,
) -> Result<ExportedFile, VaultError> {
    let state = state.inner().clone();
    let forbidden = app_protected_dirs(&app);
    tauri::async_runtime::spawn_blocking(move || {
        state.export_file(id, PathBuf::from(target_path), forbidden)
    })
    .await
    .map_err(|_| VaultError::internal())?
}

/// 主题只存放在应用配置目录，与保险库数据完全隔离。
fn theme_config_dir(app: &tauri::AppHandle) -> Result<PathBuf, ThemeError> {
    app.path().app_config_dir().map_err(|_| ThemeError::disk())
}

#[tauri::command]
fn theme_list_user(app: tauri::AppHandle) -> Result<Vec<theme_store::ThemeFile>, ThemeError> {
    theme_store::list_user_themes(&theme_config_dir(&app)?)
}

#[tauri::command]
fn theme_read_user(
    app: tauri::AppHandle,
    id: String,
) -> Result<theme_store::ThemeFile, ThemeError> {
    theme_store::read_user_theme(&theme_config_dir(&app)?, &id)
}

/// 导入前在 Rust 侧完成全部校验；写入的是规范化后的 JSON，不落原始文件。
#[tauri::command]
async fn theme_import_file(
    app: tauri::AppHandle,
    path: String,
    overwrite: bool,
) -> Result<theme_store::ThemeFile, ThemeError> {
    let config_dir = theme_config_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        theme_store::import_theme_file(&config_dir, PathBuf::from(path).as_path(), overwrite)
    })
    .await
    .map_err(|_| ThemeError::disk())?
}

#[tauri::command]
fn theme_delete_user(app: tauri::AppHandle, id: String) -> Result<(), ThemeError> {
    theme_store::delete_user_theme(&theme_config_dir(&app)?, &id)
}

#[tauri::command]
fn theme_get_active(app: tauri::AppHandle) -> Result<Option<String>, ThemeError> {
    Ok(theme_store::get_active_theme(&theme_config_dir(&app)?))
}

#[tauri::command]
fn theme_set_active(app: tauri::AppHandle, id: Option<String>) -> Result<(), ThemeError> {
    theme_store::set_active_theme(&theme_config_dir(&app)?, id.as_deref())
}

/// 安装显式菜单：macOS 默认菜单的“退出”项会直接终止进程，绕过退出状态机。
/// 这里用自定义菜单项接管 ⌘Q，使其与关闭窗口共用同一套幂等退出流程。
/// iOS/Android 没有应用菜单概念，该函数仅在桌面端编译。
#[cfg(desktop)]
fn install_menu(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};

    let quit = MenuItemBuilder::with_id("haven-quit", "退出 Haven")
        .accelerator("CmdOrCtrl+Q")
        .build(app)?;
    let app_menu = SubmenuBuilder::new(app, "Haven")
        .item(&PredefinedMenuItem::about(app, None, None)?)
        .separator()
        .item(&PredefinedMenuItem::hide(app, None)?)
        .item(&PredefinedMenuItem::hide_others(app, None)?)
        .item(&PredefinedMenuItem::show_all(app, None)?)
        .separator()
        .item(&quit)
        .build()?;
    let edit_menu = SubmenuBuilder::new(app, "编辑")
        .item(&PredefinedMenuItem::undo(app, None)?)
        .item(&PredefinedMenuItem::redo(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::cut(app, None)?)
        .item(&PredefinedMenuItem::copy(app, None)?)
        .item(&PredefinedMenuItem::paste(app, None)?)
        .item(&PredefinedMenuItem::select_all(app, None)?)
        .build()?;
    let window_menu = SubmenuBuilder::new(app, "窗口")
        .item(&PredefinedMenuItem::minimize(app, None)?)
        .item(&PredefinedMenuItem::maximize(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::close_window(app, None)?)
        .build()?;
    let menu = MenuBuilder::new(app)
        .items(&[&app_menu, &edit_menu, &window_menu])
        .build()?;
    app.set_menu(menu)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_dialog::init());

    // 桌面端接管自定义「退出 Haven」菜单项；移动端没有菜单栏。
    #[cfg(desktop)]
    let builder = builder.on_menu_event(|app, event| {
        if event.id() == "haven-quit" {
            let state = app.state::<AppState>();
            if state.exit_phase() == ExitPhase::Running {
                let handle = app.clone();
                state.begin_exit(Duration::from_secs(2), move || handle.exit(0));
            }
        }
    });

    builder
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }

            // 移动端启动时补偿上次异常终止遗留的导出明文；只处理专用目录。
            #[cfg(mobile)]
            match app.path().document_dir() {
                Ok(documents) => {
                    if let Err(error) = mobile_export::cleanup_stale_operations(&documents) {
                        eprintln!(
                            "haven: mobile export startup cleanup failed: {}",
                            error.code
                        );
                    }
                }
                Err(_) => eprintln!("haven: mobile export startup cleanup unavailable"),
            }

            let config_dir = app.path().app_config_dir()?;
            let app_cache_dir = app.path().app_cache_dir()?;
            let app_data_dir = app.path().app_data_dir().ok();
            // 缓存目录创建失败不应阻止应用启动；导出会在解析暂存目录时失败关闭。
            let _ = std::fs::create_dir_all(&app_cache_dir);
            let state = AppState::bootstrap(
                config_dir.join(session::CONFIG_FILE),
                app_cache_dir,
                app_data_dir,
            );
            app.manage(state.clone());
            // Register Session before lifecycle callbacks can capture an unlock epoch.
            #[cfg(target_os = "ios")]
            {
                if !ios_document_preview::cleanup_stale() {
                    eprintln!("haven: document preview startup cleanup failed");
                }
                if !ios_privacy::install(app.handle()) {
                    return Err("native privacy lifecycle unavailable".into());
                }
                let webview = app
                    .get_webview_window("main")
                    .ok_or("native privacy webview unavailable")?;
                webview
                    .with_webview(|platform| ios_privacy::register_webview(&platform))
                    .map_err(|_| "native privacy webview registration failed")?;
            }
            #[cfg(desktop)]
            install_menu(app.handle())?;
            // 启动恢复在后台执行，不阻塞窗口显示；进度不可取消，失败静默。
            std::thread::spawn(move || state.recover_exports());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            vault_status,
            platform_info,
            dismiss_mobile_privacy_cover,
            mobile_privacy_generation,
            prepare_mobile_export,
            discard_mobile_export,
            backup_vault_archive,
            #[cfg(target_os = "ios")]
            save_mobile_backup_archive,
            #[cfg(target_os = "ios")]
            confirm_mobile_backup_archive,
            restore_vault_archive,
            create_vault,
            open_vault,
            unlock_vault,
            lock_vault,
            import_files,
            discard_mobile_import_copies,
            cancel_import,
            list_files,
            verify_files,
            backup_vault,
            restore_vault,
            verify_backup_password,
            preview_image,
            preview_thumbnail,
            preview_video,
            preview_pdf,
            preview_document,
            preview_workbook,
            preview_office_document,
            close_office_preview,
            export_file,
            delete_file,
            set_favorite,
            rename_file,
            list_folders,
            create_folder,
            rename_folder,
            delete_folder,
            move_files,
            theme_list_user,
            theme_read_user,
            theme_import_file,
            theme_delete_user,
            theme_get_active,
            theme_set_active
        ])
        .on_window_event(|window, event| {
            // PRD Q-05：关闭主窗口即退出应用进程。
            // CloseRequested 与 ExitRequested 共享幂等状态机；这里只启动一次。
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                match state.exit_phase() {
                    ExitPhase::Done => {}
                    _ => {
                        api.prevent_close();
                        let handle = app.clone();
                        state.begin_exit(Duration::from_secs(2), move || handle.exit(0));
                    }
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| match event {
            tauri::RunEvent::ExitRequested { api, .. } => {
                // ⌘Q 与关闭窗口走同一路径；重复事件不会重新开启等待。
                let state = app_handle.state::<AppState>();
                match state.exit_phase() {
                    ExitPhase::Running => {
                        api.prevent_exit();
                        let handle = app_handle.clone();
                        state.begin_exit(Duration::from_secs(2), move || handle.exit(0));
                    }
                    ExitPhase::Stopping => api.prevent_exit(),
                    ExitPhase::Done => {}
                }
            }
            tauri::RunEvent::Exit => {
                // 兜底：无论退出流程是否完成，都清理 Rust 侧主密钥。
                app_handle.state::<AppState>().shutdown();
            }
            _ => {}
        });
}

/// 移动端清理逻辑的单元测试：只允许删除沙盒根目录内的副本。
#[cfg(all(test, unix))]
mod mobile_tests {
    use super::*;

    #[test]
    fn cleanup_removes_only_copies_inside_sandbox_roots() {
        let sandbox = tempfile::tempdir().expect("create test sandbox");
        let base = sandbox.path();
        let root = base.join("sandbox-tmp");
        let other = base.join("user-originals");
        let cache = base.join("caches");
        let nested_cache = cache.join("haven");
        std::fs::create_dir_all(&root).expect("mkdir root");
        std::fs::create_dir_all(&other).expect("mkdir other");
        std::fs::create_dir_all(&nested_cache).expect("mkdir cache");

        let copy = root.join("picked%20.txt");
        let cached_copy = cache.join("picked photo.jpg");
        let private_cache = nested_cache.join("persistent.bin");
        let original = other.join("original.txt");
        std::fs::write(&copy, b"copied plaintext").expect("write copy");
        std::fs::write(&cached_copy, b"copied plaintext").expect("write cached copy");
        std::fs::write(&private_cache, b"persistent").expect("write private cache");
        std::fs::write(&original, b"user file").expect("write original");
        std::os::unix::fs::symlink(&other, root.join("link")).expect("symlink external directory");
        std::os::unix::fs::symlink(&original, root.join("alias.txt")).expect("symlink file");

        let paths = vec![
            copy.to_string_lossy().into_owned(),
            format!("file://{}/picked%20photo.jpg", cache.display()),
            private_cache.to_string_lossy().into_owned(),
            original.to_string_lossy().into_owned(),
            root.join("../user-originals/original.txt")
                .to_string_lossy()
                .into_owned(),
            root.join("link/original.txt")
                .to_string_lossy()
                .into_owned(),
            root.join("alias.txt").to_string_lossy().into_owned(),
        ];
        cleanup_copies_inside(&paths, std::slice::from_ref(&root), Some(&cache));

        assert!(!copy.exists(), "沙盒内的副本应被删除");
        assert!(
            !cached_copy.exists(),
            "相册选择器缓存中的直接子文件应被删除"
        );
        assert!(private_cache.exists(), "应用缓存子目录必须保留");
        assert!(original.exists(), "沙盒外的用户文件不得删除");
        assert!(root.join("alias.txt").is_symlink(), "符号链接必须保留");
    }
}
