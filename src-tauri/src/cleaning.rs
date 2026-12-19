//! Only named, backend-resolved categories are accepted. Never elevate this code.
use std::{
    fs,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::Win32::{
    Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
};

const MB: u64 = 1024 * 1024;
const REPARSE_POINT: u32 = 0x400;

#[derive(Clone, serde::Serialize)]
pub struct TempCategory {
    pub id: String,
    pub label: String,
    pub path: String,
    pub size_mb: u64,
    pub file_count: u64,
    pub scan_error: Option<String>,
}
#[derive(Default, Debug, serde::Serialize)]
pub struct CleanResult {
    pub freed_mb: u64,
    pub deleted_count: u64,
    pub skipped_count: u64,
}
#[derive(Default)]
struct Stats {
    bytes: u64,
    files: u64,
    skipped: u64,
}

fn category_path(id: &str) -> Result<PathBuf, String> {
    match id {
        "user_temp" => unsafe {
            let raw = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None)
                .map_err(|e| e.to_string())?;
            let folder = raw.to_string().map_err(|e| e.to_string());
            CoTaskMemFree(Some(raw.0.cast()));
            Ok(PathBuf::from(folder?).join("Temp"))
        },
        // No hard-coded C: assumption, and no caller-provided environment variable.
        "windows_temp" => {
            let mut buffer = [0u16; 32768];
            let length = unsafe {
                windows::Win32::System::SystemInformation::GetWindowsDirectoryW(Some(&mut buffer))
            } as usize;
            if length == 0 || length >= buffer.len() {
                return Err("No se pudo localizar Windows.".into());
            }
            Ok(PathBuf::from(String::from_utf16_lossy(&buffer[..length])).join("Temp"))
        }
        _ => Err("Categoría de limpieza no autorizada.".into()),
    }
}

// Deny write/delete sharing to prevent renames and in-place reparse changes
// during traversal. OPEN_REPARSE_POINT lets us reject junctions too.
fn lock_directory(path: &Path) -> Result<fs::File, String> {
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|e| format!("No se pudo abrir {}: {e}", path.display()))?;
    let meta = handle.metadata().map_err(|e| e.to_string())?;
    if !meta.is_dir() || meta.file_attributes() & REPARSE_POINT != 0 {
        return Err("Se omitió una carpeta enlazada o no válida.".into());
    }
    // Ensure this is a real OS handle (also documents the Windows-only contract).
    let _ = handle.as_raw_handle();
    Ok(handle)
}

fn lock_ancestors(path: &Path) -> Result<Vec<fs::File>, String> {
    if !path.is_absolute() || path.parent().is_none() {
        return Err("Ruta temporal no válida.".into());
    }
    let mut parts: Vec<_> = path.ancestors().collect();
    parts.reverse();
    parts.into_iter().map(lock_directory).collect()
}

fn walk(path: &Path, delete: bool, depth: usize) -> Stats {
    let mut stats = Stats::default();
    if depth > 128 {
        stats.skipped += 1;
        return stats;
    }
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => {
            stats.skipped += 1;
            return stats;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                stats.skipped += 1;
                continue;
            }
        };
        let entry_path = entry.path();
        let meta = match fs::symlink_metadata(&entry_path) {
            Ok(meta) => meta,
            Err(_) => {
                stats.skipped += 1;
                continue;
            }
        };
        if meta.file_attributes() & REPARSE_POINT != 0 {
            stats.skipped += 1;
            continue;
        }
        if meta.is_dir() {
            let guard = match lock_directory(&entry_path) {
                Ok(guard) => guard,
                Err(_) => {
                    stats.skipped += 1;
                    continue;
                }
            };
            let child = walk(&entry_path, delete, depth + 1);
            stats.bytes += child.bytes;
            stats.files += child.files;
            stats.skipped += child.skipped;
            drop(guard);
            // remove_dir only removes an empty directory; never recursively follows a replacement.
            if delete && fs::remove_dir(&entry_path).is_err() && child.skipped == 0 {
                stats.skipped += 1;
            }
        } else if meta.is_file() {
            if !delete || fs::remove_file(&entry_path).is_ok() {
                stats.bytes += meta.len();
                stats.files += 1;
            } else {
                stats.skipped += 1;
            }
        } else {
            stats.skipped += 1;
        }
    }
    stats
}

#[tauri::command]
pub async fn get_temp_categories() -> Result<Vec<TempCategory>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut result = Vec::new();
        for (id, label) in [
            ("user_temp", "Temporales del usuario"),
            ("windows_temp", "Temporales de Windows"),
        ] {
            let path = category_path(id)?;
            let (stats, scan_error) = match lock_ancestors(&path) {
                Ok(_guards) => {
                    let stats = walk(&path, false, 0);
                    let warning = (stats.skipped > 0).then(|| {
                        format!(
                            "Escaneo parcial: {} elementos omitidos por protección o acceso.",
                            stats.skipped
                        )
                    });
                    (stats, warning)
                }
                Err(error) => (Stats::default(), Some(error)),
            };
            result.push(TempCategory {
                id: id.into(),
                label: label.into(),
                path: path.to_string_lossy().into(),
                size_mb: stats.bytes / MB,
                file_count: stats.files,
                scan_error,
            });
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn clean_temp_category(category_id: String) -> Result<CleanResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = category_path(&category_id)?;
        let _guards = lock_ancestors(&path)?;
        let stats = walk(&path, true, 0);
        Ok(CleanResult {
            freed_mb: stats.bytes / MB,
            deleted_count: stats.files,
            skipped_count: stats.skipped,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-cleaning")
            .join(format!(
                "{}-{}-{id}",
                std::process::id(),
                crate::runtime::now_ms()
            ));
        fs::create_dir_all(&path).unwrap();
        path
    }
    #[test]
    fn rejects_paths_instead_of_category_ids() {
        assert!(category_path(r"D:\Documents").is_err());
        assert!(category_path("../user_temp").is_err());
    }
    #[test]
    fn sums_bytes_before_converting_nested_folders() {
        let root = fixture();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/one"), vec![0; 700_000]).unwrap();
        fs::write(root.join("a/b/two"), vec![0; 700_000]).unwrap();
        let _guard = lock_directory(&root).unwrap();
        assert_eq!(walk(&root, false, 0).bytes, 1_400_000);
        let result = walk(&root, true, 0);
        assert_eq!(result.bytes / MB, 1);
        assert_eq!(result.files, 2);
        assert_eq!(result.skipped, 0);
        drop(_guard);
        fs::remove_dir(&root).unwrap();
    }
    #[test]
    fn junction_does_not_delete_external_files() {
        use std::os::windows::process::CommandExt;
        let root = fixture();
        let external = fixture();
        fs::write(external.join("keep.txt"), b"keep").unwrap();
        let junction = root.join("linked");
        let result = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&external)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let _guard = lock_directory(&root).unwrap();
        let stats = walk(&root, true, 0);
        assert_eq!(stats.skipped, 1);
        assert!(external.join("keep.txt").exists());
        assert!(lock_ancestors(&junction).is_err());
        drop(_guard);
        fs::remove_dir(&junction).unwrap();
        fs::remove_dir(&root).unwrap();
        fs::remove_file(external.join("keep.txt")).unwrap();
        fs::remove_dir(&external).unwrap();
    }
}
