//! 最小 USTAR 归档实现，仅用于 iOS 的「单文件备份」打包/解包。
//!
//! 设计说明：
//! - 归档内只存放**已经加密**的保险库数据（`vault.json`、`index.hvn`、`files/**`），
//!   不做任何加解密，也不引入新的加密格式；安全强度等同保险库本身。
//! - 只支持普通文件与目录，忽略符号链接、设备文件等，避免解包越界。
//! - 解包严格拒绝绝对路径与 `..` 组件，防止路径穿越。
//! - 不依赖第三方 crate，避免为移动端引入额外依赖。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::vault::VaultError;

const BLOCK: usize = 512;
const NAME_LEN: usize = 100;
const PREFIX_LEN: usize = 155;

fn archive_invalid() -> VaultError {
    VaultError::new("ARCHIVE_INVALID", "备份归档已损坏或格式不受支持。")
}

fn archive_io() -> VaultError {
    VaultError::new("ARCHIVE_IO", "读写备份归档失败，请重试。")
}

fn octal(value: u64, width: usize) -> Vec<u8> {
    // 宽度含结尾的 NUL 或空格；这里用 "0" 右对齐的八进制，并以 NUL 结尾。
    let digits = format!("{:o}", value);
    let mut out = vec![b'0'; width - 1 - digits.len().min(width - 1)];
    out.extend_from_slice(&digits.as_bytes()[digits.len().saturating_sub(width - 1)..]);
    out.push(0);
    out.truncate(width);
    out
}

fn write_header(
    out: &mut impl Write,
    name: &str,
    size: u64,
    is_dir: bool,
    mtime: u64,
) -> io::Result<()> {
    let (prefix, base) = split_name(name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "路径过长，无法写入归档"))?;
    let mut header = [0u8; BLOCK];
    header[..base.len()].copy_from_slice(base.as_bytes());
    header[100..108].copy_from_slice(&octal(if is_dir { 0o755 } else { 0o600 }, 8));
    header[108..116].copy_from_slice(&octal(0, 8));
    header[116..124].copy_from_slice(&octal(0, 8));
    header[124..136].copy_from_slice(&octal(if is_dir { 0 } else { size }, 12));
    header[136..148].copy_from_slice(&octal(mtime, 12));
    header[148..156].copy_from_slice(b"        ");
    header[156] = if is_dir { b'5' } else { b'0' };
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    if let Some(prefix) = prefix {
        header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    }
    let checksum: u32 = header.iter().map(|byte| *byte as u32).sum();
    let text = format!("{:06o}\0 ", checksum);
    header[148..156].copy_from_slice(text.as_bytes());
    out.write_all(&header)
}

/// ustar 的 name 最多 100 字节，超出部分拆到 prefix（最多 155 字节）。
/// 找不到可用切分点时返回 None。
fn split_name(name: &str) -> Option<(Option<&str>, &str)> {
    if name.len() <= NAME_LEN {
        return Some((None, name));
    }
    let bytes = name.as_bytes();
    for (idx, byte) in bytes.iter().enumerate().rev() {
        if *byte != b'/' || idx > PREFIX_LEN || !name.is_char_boundary(idx) {
            continue;
        }
        let base = &name[idx + 1..];
        if base.is_empty() || base.len() > NAME_LEN || !name.is_char_boundary(idx + 1) {
            continue;
        }
        return Some((Some(&name[..idx]), base));
    }
    None
}

fn pad(len: usize) -> usize {
    (BLOCK - len % BLOCK) % BLOCK
}

/// 把 `root` 目录下的普通文件与目录写入 `out`，路径相对于 `root`。
pub fn pack_dir(root: &Path, out: &mut impl Write) -> Result<(), VaultError> {
    let mut entries = Vec::new();
    collect(root, root, &mut entries)?;
    entries.sort();
    let mtime = crate::vault::unix_now()?;
    for relative in entries {
        let path = root.join(&relative);
        let is_dir = path.is_dir();
        let size = if is_dir {
            0
        } else {
            fs::metadata(&path).map_err(|_| archive_io())?.len()
        };
        let mut name = relative.replace('\\', "/");
        if is_dir && !name.ends_with('/') {
            name.push('/');
        }
        write_header(out, &name, size, is_dir, mtime).map_err(|_| archive_invalid())?;
        if !is_dir {
            let mut file = File::open(&path).map_err(|_| archive_io())?;
            let copied = io::copy(&mut file, out).map_err(|_| archive_io())?;
            if copied != size {
                return Err(archive_io());
            }
            out.write_all(&vec![0u8; pad(size as usize)])
                .map_err(|_| archive_io())?;
        }
    }
    out.write_all(&[0u8; BLOCK * 2]).map_err(|_| archive_io())
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), VaultError> {
    for entry in fs::read_dir(dir).map_err(|_| archive_io())? {
        let entry = entry.map_err(|_| archive_io())?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|_| archive_io())?;
        if !(meta.is_dir() || meta.is_file()) {
            // 跳过符号链接与特殊文件，备份中不需要。
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|_| archive_io())?
            .to_string_lossy()
            .into_owned();
        if meta.is_dir() {
            out.push(relative);
            collect(root, &path, out)?;
        } else {
            out.push(relative);
        }
    }
    Ok(())
}

fn parse_octal(block: &[u8]) -> Option<u64> {
    let text: String = block
        .iter()
        .take_while(|byte| **byte != 0 && **byte != b' ')
        .map(|byte| *byte as char)
        .collect();
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text.trim(), 8).ok()
}

fn cstr(block: &[u8]) -> String {
    let end = block
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(block.len());
    String::from_utf8_lossy(&block[..end]).into_owned()
}

/// 安全校验：只接受相对路径，且不含 `..`。
fn safe_relative(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    if path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 解包到 `dest`（必须已存在且为空）。返回解出的文件数。
pub fn unpack_to(input: &mut impl Read, dest: &Path) -> Result<u64, VaultError> {
    let mut files = 0u64;
    let mut header = [0u8; BLOCK];
    loop {
        match input.read_exact(&mut header) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(archive_io()),
        }
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let name = {
            let base = cstr(&header[..NAME_LEN]);
            let prefix = cstr(&header[345..345 + PREFIX_LEN]);
            if prefix.is_empty() {
                base
            } else {
                format!("{prefix}/{base}")
            }
        };
        let size = parse_octal(&header[124..136]).ok_or_else(archive_invalid)?;
        let typeflag = header[156];
        let relative = safe_relative(&name).ok_or_else(archive_invalid)?;
        let target = dest.join(&relative);
        match typeflag {
            b'5' => {
                fs::create_dir_all(&target).map_err(|_| archive_io())?;
            }
            b'0' | 0 => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|_| archive_io())?;
                }
                let mut file = File::create(&target).map_err(|_| archive_io())?;
                let copied =
                    io::copy(&mut input.take(size), &mut file).map_err(|_| archive_io())?;
                if copied != size {
                    return Err(archive_invalid());
                }
                file.sync_all().ok();
                files += 1;
                let skip = pad(size as usize);
                if skip > 0 {
                    let mut buf = vec![0u8; skip];
                    input.read_exact(&mut buf).map_err(|_| archive_invalid())?;
                }
            }
            // 其它类型（链接、设备等）不参与备份，跳过数据区。
            _ => {
                let skip = size as usize + pad(size as usize);
                let mut buf = vec![0u8; skip];
                input.read_exact(&mut buf).map_err(|_| archive_invalid())?;
            }
        }
    }
    if files == 0 {
        return Err(archive_invalid());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "haven-archive-{tag}-{}-{}",
            std::process::id(),
            crate::vault::random_suffix().expect("suffix")
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn round_trip_preserves_bytes_and_structure() {
        let src = temp_dir("src");
        fs::create_dir_all(src.join("我的保险库/files/ab")).expect("mkdir");
        fs::create_dir_all(src.join("我的保险库/tmp")).expect("mkdir");
        let payload = vec![7u8; 4096 + 33];
        fs::write(src.join("我的保险库/vault.json"), b"{\"v\":1}").expect("write");
        fs::write(src.join("我的保险库/files/ab/deadbeef.hvn"), &payload).expect("write");
        fs::write(src.join("我的保险库/index.hvn"), vec![1u8; 4096]).expect("write");

        let mut buffer = Vec::new();
        pack_dir(&src.join("我的保险库"), &mut buffer).expect("pack");

        let dest = temp_dir("dest");
        let files = unpack_to(&mut Cursor::new(buffer), &dest).expect("unpack");
        assert_eq!(files, 3);
        assert_eq!(
            fs::read(dest.join("vault.json")).expect("read"),
            b"{\"v\":1}"
        );
        assert_eq!(
            fs::read(dest.join("files/ab/deadbeef.hvn")).expect("read"),
            payload
        );
        assert!(dest.join("tmp").is_dir());

        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn rejects_path_traversal() {
        let mut buffer = Vec::new();
        write_header(&mut buffer, "../escape.txt", 1, false, 0).expect("header");
        buffer.extend_from_slice(b"x");
        buffer.extend_from_slice(&vec![0u8; pad(1)]);
        buffer.extend_from_slice(&[0u8; BLOCK * 2]);

        let dest = temp_dir("traversal");
        let err = unpack_to(&mut Cursor::new(buffer), &dest).expect_err("must reject");
        assert_eq!(err.code, "ARCHIVE_INVALID");
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn rejects_truncated_archive() {
        let mut buffer = Vec::new();
        write_header(&mut buffer, "a.bin", 100, false, 0).expect("header");
        buffer.extend_from_slice(&[0u8; 10]);
        let dest = temp_dir("truncated");
        assert!(unpack_to(&mut Cursor::new(buffer), &dest).is_err());
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn long_paths_use_prefix_field() {
        let src = temp_dir("long");
        // 目录名 96 字节，文件名 50 字节，整体超过 name 字段上限，需要 prefix 拆分。
        let deep = format!("files/{}", "y".repeat(90));
        fs::create_dir_all(src.join(&deep)).expect("mkdir");
        let file = "z".repeat(50);
        fs::write(src.join(&deep).join(&file), b"data").expect("write");

        let mut buffer = Vec::new();
        pack_dir(&src, &mut buffer).expect("pack");
        let dest = temp_dir("longdest");
        unpack_to(&mut Cursor::new(buffer), &dest).expect("unpack");
        assert_eq!(
            fs::read(dest.join(&deep).join(&file)).expect("read"),
            b"data"
        );

        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn rejects_names_too_long_for_ustar() {
        let src = temp_dir("toolong");
        let component = "q".repeat(180);
        fs::create_dir_all(src.join(&component)).expect("mkdir");
        let mut buffer = Vec::new();
        assert!(pack_dir(&src, &mut buffer).is_err());
        let _ = fs::remove_dir_all(&src);
    }
}
