//! 移动端系统导出面板使用的沙盒暂存区。
//!
//! 所有文件都位于 `Documents/mobile-exports/<操作 ID>/`，操作 ID 由 Rust 使用
//! 操作系统随机数生成。正常导出结束由前端 `finally` 触发清理；启动时只清理
//! 这个专用目录，补偿崩溃或进程被杀死时未执行的清理。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::vault::{self, VaultError};

const EXPORTS_DIR: &str = "mobile-exports";
const OPERATION_ID_LEN: usize = 16;
const BACKUP_READY_MARKER: &str = ".haven-backup-ready";

pub struct ExportOperation {
    pub id: String,
    pub directory: PathBuf,
}

impl ExportOperation {
    /// tauri-plugin-dialog 的 iOS `save` 以该相对路径解析 Documents 下的源文件。
    pub fn dialog_path(&self, file_name: &str) -> String {
        format!("{EXPORTS_DIR}/{}/{file_name}", self.id)
    }

    pub fn mark_backup_ready(&self) -> Result<(), VaultError> {
        vault::create_private_file(&self.directory.join(BACKUP_READY_MARKER))?;
        Ok(())
    }
}

fn rejected() -> VaultError {
    VaultError::new("EXPORT_PATH_REJECTED", "导出临时文件位置不受支持。")
}

fn valid_operation_id(id: &str) -> bool {
    id.len() == OPERATION_ID_LEN
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn root(documents: &Path) -> PathBuf {
    documents.join(EXPORTS_DIR)
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder.create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir(path)
}

fn ensure_root(documents: &Path) -> Result<PathBuf, VaultError> {
    let root = root(documents);
    match fs::symlink_metadata(&root) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(rejected());
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            create_private_dir(&root).map_err(|_| VaultError::disk())?;
        }
        Err(_) => return Err(VaultError::disk()),
    }
    Ok(root)
}

/// 为一次导出创建独立随机目录；冲突时重试，不覆盖已有目录。
pub fn create_operation(documents: &Path) -> Result<ExportOperation, VaultError> {
    let root = ensure_root(documents)?;
    for _ in 0..4 {
        let id = vault::random_suffix()?;
        let directory = root.join(&id);
        match create_private_dir(&directory) {
            Ok(()) => return Ok(ExportOperation { id, directory }),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(VaultError::disk()),
        }
    }
    Err(VaultError::disk())
}

/// Resolve a prepared backup using only a Rust-generated operation ID. Files
/// staged by the ordinary single-file export command are never backup sources.
#[cfg(any(target_os = "ios", test))]
pub fn prepared_backup(documents: &Path, id: &str) -> Result<(String, u64), VaultError> {
    if !valid_operation_id(id) {
        return Err(rejected());
    }
    let root = root(documents);
    let directory = root.join(id);
    for path in [&root, &directory] {
        if !fs::symlink_metadata(path).map_err(|_| rejected())?.is_dir() {
            return Err(rejected());
        }
    }
    let marker = directory.join(BACKUP_READY_MARKER);
    if !fs::symlink_metadata(marker)
        .map_err(|_| rejected())?
        .is_file()
    {
        return Err(rejected());
    }
    let mut archive = None;
    for entry in fs::read_dir(&directory).map_err(|_| rejected())? {
        let entry = entry.map_err(|_| rejected())?;
        let name = entry.file_name();
        if name == BACKUP_READY_MARKER {
            continue;
        }
        let name = name.to_str().ok_or_else(rejected)?;
        let metadata = fs::symlink_metadata(entry.path()).map_err(|_| rejected())?;
        if archive.is_some()
            || !name.ends_with(".havenbak")
            || !metadata.is_file()
            || metadata.len() == 0
        {
            return Err(rejected());
        }
        archive = Some((format!("{EXPORTS_DIR}/{id}/{name}"), metadata.len()));
    }
    archive.ok_or_else(rejected)
}

#[cfg(any(target_os = "ios", test))]
pub fn unconfirmed_backup() -> VaultError {
    VaultError::new(
        "BACKUP_SAVE_UNCONFIRMED",
        "无法确认备份完整保存，请检查归档后重试。",
    )
}

#[cfg(any(target_os = "ios", test))]
fn reselect_backup() -> VaultError {
    VaultError::new(
        "BACKUP_SAVE_RESELECT_REQUIRED",
        "系统未允许直接读取保存位置，请选回刚保存的归档进行校验。",
    )
}

/// The system picker returning a URL is not proof that the destination contains
/// the archive. Reject missing, empty, or partial files instead of reporting success.
#[cfg(any(target_os = "ios", test))]
pub fn confirm_saved_backup(
    documents: &Path,
    path: &Path,
    expected_bytes: u64,
) -> Result<u64, VaultError> {
    if !path.is_absolute() {
        return Err(unconfirmed_backup());
    }
    let metadata = fs::symlink_metadata(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::PermissionDenied => reselect_backup(),
        _ => unconfirmed_backup(),
    })?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() != expected_bytes {
        return Err(unconfirmed_backup());
    }
    // The staged source will be discarded even if the user picked its folder.
    let staging = fs::canonicalize(root(documents)).map_err(|_| unconfirmed_backup())?;
    let destination = fs::canonicalize(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::PermissionDenied => reselect_backup(),
        _ => unconfirmed_backup(),
    })?;
    if destination.starts_with(staging) {
        return Err(unconfirmed_backup());
    }
    Ok(metadata.len())
}

/// Verify the system-imported copy when the original export URL is inaccessible.
/// Count equality alone cannot authenticate a user-selected file. Compare the
/// actual encrypted bytes in bounded chunks without adding a new archive format.
#[cfg(any(target_os = "ios", test))]
pub fn confirm_reselected_backup(
    documents: &Path,
    id: &str,
    picked_copy: &Path,
) -> Result<u64, VaultError> {
    use std::io::Read;

    let (source, bytes) = prepared_backup(documents, id)?;
    let canonical_copy = fs::canonicalize(picked_copy).map_err(|_| unconfirmed_backup())?;
    let staging = fs::canonicalize(root(documents)).map_err(|_| unconfirmed_backup())?;
    if canonical_copy.starts_with(staging) {
        return Err(unconfirmed_backup());
    }
    let mut source = crate::backup::open_regular_file(&documents.join(source))
        .map_err(|_| unconfirmed_backup())?;
    let mut copy =
        crate::backup::open_regular_file(picked_copy).map_err(|_| unconfirmed_backup())?;
    if copy.metadata().map_err(|_| unconfirmed_backup())?.len() != bytes {
        return Err(unconfirmed_backup());
    }

    let mut left = [0u8; 32 * 1024];
    let mut right = [0u8; 32 * 1024];
    let mut remaining = bytes;
    while remaining > 0 {
        let amount = remaining.min(left.len() as u64) as usize;
        source
            .read_exact(&mut left[..amount])
            .map_err(|_| unconfirmed_backup())?;
        copy.read_exact(&mut right[..amount])
            .map_err(|_| unconfirmed_backup())?;
        if left[..amount] != right[..amount] {
            return Err(unconfirmed_backup());
        }
        remaining -= amount as u64;
    }
    if source
        .read(&mut left[..1])
        .map_err(|_| unconfirmed_backup())?
        != 0
        || copy
            .read(&mut right[..1])
            .map_err(|_| unconfirmed_backup())?
            != 0
    {
        return Err(unconfirmed_backup());
    }
    Ok(bytes)
}

/// 按操作 ID 删除一次导出的整个暂存目录；不存在视为已清理。
pub fn discard_operation(documents: &Path, operation_id: &str) -> Result<(), VaultError> {
    if !valid_operation_id(operation_id) {
        return Err(rejected());
    }
    let root = root(documents);
    let root_metadata = match fs::symlink_metadata(&root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(VaultError::disk()),
    };
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err(rejected());
    }
    let operation = root.join(operation_id);
    let metadata = match fs::symlink_metadata(&operation) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(VaultError::disk()),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(rejected());
    }
    let canonical_root = fs::canonicalize(&root).map_err(|_| VaultError::disk())?;
    let canonical_operation = fs::canonicalize(&operation).map_err(|_| VaultError::disk())?;
    if canonical_operation.parent() != Some(canonical_root.as_path()) {
        return Err(rejected());
    }
    fs::remove_dir_all(canonical_operation).map_err(|_| VaultError::disk())
}

/// 启动补偿清理。只遍历专用根目录的直接子项，绝不扫描 Documents 其它内容。
/// 子项若是符号链接，只删除链接本身，不跟随到目标。
#[cfg(any(mobile, test))]
pub fn cleanup_stale_operations(documents: &Path) -> Result<u64, VaultError> {
    let root = root(documents);
    let root_metadata = match fs::symlink_metadata(&root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(_) => return Err(VaultError::disk()),
    };
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err(rejected());
    }
    let entries = fs::read_dir(&root).map_err(|_| VaultError::disk())?;
    let mut removed = 0u64;
    for entry in entries {
        let entry = entry.map_err(|_| VaultError::disk())?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(|_| VaultError::disk())?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            // std::fs::remove_dir_all 不跟随目录内的符号链接。
            fs::remove_dir_all(&path).map_err(|_| VaultError::disk())?;
        } else {
            fs::remove_file(&path).map_err(|_| VaultError::disk())?;
        }
        removed += 1;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_plain_operation(documents: &Path, content: &[u8]) -> ExportOperation {
        let operation = create_operation(documents).expect("operation");
        fs::write(operation.directory.join("plain.txt"), content).expect("write plain");
        operation
    }

    #[test]
    fn only_a_ready_nonempty_backup_resolves_to_its_full_picker_path() {
        let documents = tempfile::tempdir().expect("documents");
        let operation = create_operation(documents.path()).expect("operation");
        let name = "Haven-备份-1.havenbak";
        let archive = operation.directory.join(name);
        fs::write(&archive, b"encrypted archive").expect("test archive");
        assert!(prepared_backup(documents.path(), &operation.id).is_err());
        operation.mark_backup_ready().expect("ready");
        assert_eq!(
            prepared_backup(documents.path(), &operation.id).expect("prepared"),
            (operation.dialog_path(name), 17)
        );
        fs::write(archive, []).expect("empty archive");
        assert!(prepared_backup(documents.path(), &operation.id).is_err());
        assert!(prepared_backup(documents.path(), "../outside").is_err());
    }

    #[test]
    fn save_result_requires_a_nonempty_complete_file_outside_staging() {
        let documents = tempfile::tempdir().expect("documents");
        let staging = create_plain_operation(documents.path(), b"sample");
        let destination = documents.path().join("saved.havenbak");
        assert_eq!(
            confirm_saved_backup(documents.path(), &destination, 6)
                .expect_err("unavailable destination")
                .code,
            "BACKUP_SAVE_RESELECT_REQUIRED",
        );
        fs::write(&destination, []).expect("empty destination");
        assert!(confirm_saved_backup(documents.path(), &destination, 6).is_err());
        fs::write(&destination, b"part").expect("partial destination");
        assert!(confirm_saved_backup(documents.path(), &destination, 6).is_err());
        fs::write(&destination, b"sample").expect("saved backup");
        assert_eq!(
            confirm_saved_backup(documents.path(), &destination, 6).expect("confirmed"),
            6,
        );
        assert!(
            confirm_saved_backup(documents.path(), &staging.directory.join("plain.txt"), 6,)
                .is_err()
        );
    }

    #[test]
    fn reselected_copy_must_match_exact_contents_and_not_be_staging() {
        let documents = tempfile::tempdir().expect("documents");
        let operation = create_operation(documents.path()).expect("operation");
        let source = operation.directory.join("Haven-备份-1.havenbak");
        let picked = documents.path().join("picked.havenbak");
        fs::write(&source, b"abcdef").expect("archive");
        operation.mark_backup_ready().expect("ready");
        assert!(confirm_reselected_backup(documents.path(), &operation.id, &source).is_err());

        fs::write(&picked, b"abcdeg").expect("wrong file of same size");
        assert!(confirm_reselected_backup(documents.path(), &operation.id, &picked).is_err());
        fs::write(&picked, b"abcdef").expect("matching file");
        assert_eq!(
            confirm_reselected_backup(documents.path(), &operation.id, &picked).expect("confirmed"),
            6,
        );
    }

    #[test]
    fn creates_isolated_private_operation_and_discards_it() {
        let documents = tempfile::tempdir().expect("documents");
        let operation = create_plain_operation(documents.path(), b"export");
        assert!(operation.directory.starts_with(root(documents.path())));
        assert_eq!(
            operation.dialog_path("plain.txt"),
            format!("mobile-exports/{}/plain.txt", operation.id)
        );
        assert!(operation.directory.join("plain.txt").exists());

        discard_operation(documents.path(), &operation.id).expect("discard");
        assert!(!operation.directory.exists());
        // 取消或重复回调不会报错。
        discard_operation(documents.path(), &operation.id).expect("idempotent");
    }

    #[test]
    fn failed_export_partial_file_is_removed_by_normal_cleanup() {
        let documents = tempfile::tempdir().expect("documents");
        let operation = create_plain_operation(documents.path(), b"partial");
        discard_operation(documents.path(), &operation.id).expect("discard partial");
        assert!(!operation.directory.exists());
    }

    #[test]
    fn startup_cleanup_removes_stale_files_without_touching_other_documents() {
        let documents = tempfile::tempdir().expect("documents");
        let stale = create_plain_operation(documents.path(), b"stale");
        let stray_file = root(documents.path()).join("interrupted.tmp");
        fs::write(&stray_file, b"incomplete").expect("stray");
        let outside = documents.path().join("user-file.txt");
        fs::write(&outside, b"user data").expect("outside");

        let removed = cleanup_stale_operations(documents.path()).expect("startup cleanup");
        assert_eq!(removed, 2);
        assert!(root(documents.path()).exists());
        assert!(!stale.directory.exists());
        assert!(!stray_file.exists());
        assert_eq!(fs::read(outside).expect("outside remains"), b"user data");
    }

    #[test]
    fn discard_rejects_traversal_and_out_of_bounds_identifiers() {
        let documents = tempfile::tempdir().expect("documents");
        let outside = documents.path().join("user-file.txt");
        fs::write(&outside, b"user data").expect("outside");
        let absolute = outside.to_string_lossy().into_owned();
        for invalid in [
            "../user-file.txt",
            "..",
            "mobile-exports/a",
            "not-an-operation",
            absolute.as_str(),
        ] {
            let err = discard_operation(documents.path(), invalid).expect_err("must reject");
            assert_eq!(err.code, "EXPORT_PATH_REJECTED");
        }
        assert!(outside.exists());
    }

    #[cfg(unix)]
    #[test]
    fn discard_rejects_symlink_operation_without_touching_target() {
        use std::os::unix::fs::symlink;

        let documents = tempfile::tempdir().expect("documents");
        let outside = tempfile::tempdir().expect("outside");
        let target = outside.path().join("user-file.txt");
        fs::write(&target, b"user data").expect("outside");
        let operation = create_operation(documents.path()).expect("operation");
        fs::remove_dir(&operation.directory).expect("empty operation");
        symlink(outside.path(), &operation.directory).expect("symlink");

        let err = discard_operation(documents.path(), &operation.id).expect_err("must reject");
        assert_eq!(err.code, "EXPORT_PATH_REJECTED");
        assert_eq!(fs::read(target).expect("target remains"), b"user data");
    }

    #[cfg(unix)]
    #[test]
    fn startup_cleanup_unlinks_symlink_without_following_it() {
        use std::os::unix::fs::symlink;

        let documents = tempfile::tempdir().expect("documents");
        let outside = tempfile::tempdir().expect("outside");
        let target = outside.path().join("user-file.txt");
        fs::write(&target, b"user data").expect("outside");
        let operation = create_operation(documents.path()).expect("operation");
        fs::remove_dir(&operation.directory).expect("empty operation");
        symlink(outside.path(), &operation.directory).expect("symlink");

        cleanup_stale_operations(documents.path()).expect("cleanup");
        assert!(fs::symlink_metadata(&operation.directory).is_err());
        assert_eq!(fs::read(target).expect("target remains"), b"user data");
    }

    #[test]
    fn operations_do_not_affect_each_other() {
        let documents = tempfile::tempdir().expect("documents");
        let first = create_plain_operation(documents.path(), b"first");
        let second = create_plain_operation(documents.path(), b"second");
        assert_ne!(first.id, second.id);

        discard_operation(documents.path(), &first.id).expect("discard first");
        assert!(!first.directory.exists());
        assert_eq!(
            fs::read(second.directory.join("plain.txt")).expect("second"),
            b"second"
        );
        discard_operation(documents.path(), &second.id).expect("discard second");
    }
}
