use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::i18n::t;

static TMP_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathSecurityError {
    EmptyPath,
    InvalidPath,
    NullByte,
    ForbiddenGitMetadata,
    RepoRootInvalid(String),
    NotFound,
    NotAFile,
    EscapesRepository,
    SymlinkNotAllowed,
    Io(String),
}

impl fmt::Display for PathSecurityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PathSecurityError::EmptyPath => {
                write!(f, "{}", t("Ruta de archivo vacía.", "Empty file path."))
            }
            PathSecurityError::InvalidPath => {
                write!(
                    f,
                    "{}",
                    t("Ruta de archivo inválida.", "Invalid file path.")
                )
            }
            PathSecurityError::NullByte => write!(
                f,
                "{}",
                t(
                    "La ruta contiene un byte nulo no permitido.",
                    "Path contains a forbidden null byte.",
                )
            ),
            PathSecurityError::ForbiddenGitMetadata => write!(
                f,
                "{}",
                t(
                    "Acceso denegado: no se permite operar dentro de .git.",
                    "Access denied: operating inside .git is not allowed.",
                )
            ),
            PathSecurityError::RepoRootInvalid(detail) => write!(
                f,
                "{}: {detail}",
                t(
                    "No se pudo resolver la carpeta del repositorio",
                    "Failed to resolve repository directory",
                )
            ),
            PathSecurityError::NotFound => {
                write!(f, "{}", t("Archivo no encontrado.", "File not found."))
            }
            PathSecurityError::NotAFile => write!(
                f,
                "{}",
                t(
                    "La ruta no corresponde a un archivo regular.",
                    "Path does not point to a regular file.",
                )
            ),
            PathSecurityError::EscapesRepository => write!(
                f,
                "{}",
                t(
                    "Acceso denegado: la ruta apunta fuera del repositorio.",
                    "Access denied: path points outside the repository.",
                )
            ),
            PathSecurityError::SymlinkNotAllowed => write!(
                f,
                "{}",
                t(
                    "Operación bloqueada: el destino es un enlace simbólico.",
                    "Operation blocked: target is a symbolic link.",
                )
            ),
            PathSecurityError::Io(detail) => write!(f, "{detail}"),
        }
    }
}

impl std::error::Error for PathSecurityError {}

/// Validates a repository-relative path lexically.
/// Does NOT trim whitespace because leading/trailing spaces are legal in POSIX file names.
pub fn validate_relative_path(rel_path: &str) -> Result<PathBuf, PathSecurityError> {
    if rel_path.is_empty() {
        return Err(PathSecurityError::EmptyPath);
    }
    if rel_path.contains('\0') {
        return Err(PathSecurityError::NullByte);
    }

    let path = Path::new(rel_path);
    if path.is_absolute() {
        return Err(PathSecurityError::InvalidPath);
    }

    let mut clean = PathBuf::new();
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                if seg.to_string_lossy().eq_ignore_ascii_case(".git") {
                    return Err(PathSecurityError::ForbiddenGitMetadata);
                }
                clean.push(seg);
                has_normal = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PathSecurityError::InvalidPath);
            }
        }
    }

    if !has_normal {
        return Err(PathSecurityError::InvalidPath);
    }
    Ok(clean)
}

/// Canonicalizes the repository root directory and ensures it is an existing directory.
pub fn canonicalize_repo_root(repo_path: &str) -> Result<PathBuf, PathSecurityError> {
    if repo_path.is_empty() || repo_path.contains('\0') {
        return Err(PathSecurityError::RepoRootInvalid(
            t("ruta inválida", "invalid path").to_string(),
        ));
    }
    let root = Path::new(repo_path);
    let canon =
        fs::canonicalize(root).map_err(|e| PathSecurityError::RepoRootInvalid(e.to_string()))?;
    let meta =
        fs::metadata(&canon).map_err(|e| PathSecurityError::RepoRootInvalid(e.to_string()))?;
    if !meta.is_dir() {
        return Err(PathSecurityError::RepoRootInvalid(
            t("no es un directorio", "not a directory").to_string(),
        ));
    }
    Ok(canon)
}

fn ensure_contained(canon_repo: &Path, candidate: &Path) -> Result<(), PathSecurityError> {
    if candidate.starts_with(canon_repo) {
        Ok(())
    } else {
        Err(PathSecurityError::EscapesRepository)
    }
}

fn check_existing_ancestor_symlinks(
    canon_repo: &Path,
    rel: &Path,
) -> Result<(PathBuf, Vec<std::ffi::OsString>), PathSecurityError> {
    let comps: Vec<std::ffi::OsString> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_os_string()),
            _ => None,
        })
        .collect();
    let mut current = canon_repo.to_path_buf();
    let mut idx = 0usize;
    while idx < comps.len() {
        let next = current.join(&comps[idx]);
        match fs::symlink_metadata(&next) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let canon_next = fs::canonicalize(&next)
                        .map_err(|_| PathSecurityError::EscapesRepository)?;
                    ensure_contained(canon_repo, &canon_next)?;
                    current = canon_next;
                } else {
                    current = next;
                }
                idx += 1;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                break;
            }
            Err(e) => {
                return Err(PathSecurityError::Io(e.to_string()));
            }
        }
    }
    Ok((current, comps[idx..].to_vec()))
}

/// Resolves an existing regular file strictly contained inside `repo_path`.
/// Follows symlinks only when their resolved target stays within the repository root.
pub fn resolve_existing_repo_file(
    repo_path: &str,
    rel_path: &str,
) -> Result<PathBuf, PathSecurityError> {
    let canon_repo = canonicalize_repo_root(repo_path)?;
    resolve_existing_repo_file_with_root(&canon_repo, rel_path)
}

/// Same as `resolve_existing_repo_file`, reusing an already-canonicalized repository root.
pub fn resolve_existing_repo_file_with_root(
    canon_repo: &Path,
    rel_path: &str,
) -> Result<PathBuf, PathSecurityError> {
    let rel = validate_relative_path(rel_path)?;

    let comps: Vec<std::ffi::OsString> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_os_string()),
            _ => None,
        })
        .collect();
    let (last, parents) = comps.split_last().ok_or(PathSecurityError::InvalidPath)?;

    let mut current = canon_repo.to_path_buf();
    for seg in parents {
        let next = current.join(seg);
        let meta = match fs::symlink_metadata(&next) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(PathSecurityError::NotFound),
            Err(e) => return Err(PathSecurityError::Io(e.to_string())),
        };
        if meta.file_type().is_symlink() {
            let canon_next =
                fs::canonicalize(&next).map_err(|_| PathSecurityError::EscapesRepository)?;
            ensure_contained(canon_repo, &canon_next)?;
            current = canon_next;
        } else {
            current = next;
        }
    }

    let target = current.join(last);
    let target_meta = match fs::symlink_metadata(&target) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(PathSecurityError::NotFound),
        Err(e) => return Err(PathSecurityError::Io(e.to_string())),
    };

    let canon_target = if target_meta.file_type().is_symlink() {
        let resolved =
            fs::canonicalize(&target).map_err(|_| PathSecurityError::EscapesRepository)?;
        ensure_contained(canon_repo, &resolved)?;
        resolved
    } else {
        let resolved =
            fs::canonicalize(&target).map_err(|e| PathSecurityError::Io(e.to_string()))?;
        ensure_contained(canon_repo, &resolved)?;
        resolved
    };

    let final_meta =
        fs::metadata(&canon_target).map_err(|e| PathSecurityError::Io(e.to_string()))?;
    if !final_meta.is_file() {
        return Err(PathSecurityError::NotAFile);
    }
    Ok(canon_target)
}

/// Resolves a destination path inside `repo_path` for creating or atomically overwriting a file.
/// Rejects symlinks at the final target and rejects any ancestor symlink escaping the repository.
pub fn resolve_repo_path_for_write(
    repo_path: &str,
    rel_path: &str,
) -> Result<PathBuf, PathSecurityError> {
    let rel = validate_relative_path(rel_path)?;
    let canon_repo = canonicalize_repo_root(repo_path)?;

    let comps: Vec<std::ffi::OsString> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_os_string()),
            _ => None,
        })
        .collect();
    let (last, parents) = comps.split_last().ok_or(PathSecurityError::InvalidPath)?;

    let mut current = canon_repo.clone();
    let mut missing_parent = false;
    for seg in parents {
        if missing_parent {
            current.push(seg);
            continue;
        }
        let next = current.join(seg);
        match fs::symlink_metadata(&next) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let canon_next = fs::canonicalize(&next)
                        .map_err(|_| PathSecurityError::EscapesRepository)?;
                    ensure_contained(&canon_repo, &canon_next)?;
                    current = canon_next;
                } else {
                    if !meta.is_dir() {
                        return Err(PathSecurityError::Io(
                            t(
                                "Un componente de la ruta padre no es un directorio.",
                                "A parent path component is not a directory.",
                            )
                            .to_string(),
                        ));
                    }
                    current = next;
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let canon_anc =
                    fs::canonicalize(&current).map_err(|e| PathSecurityError::Io(e.to_string()))?;
                ensure_contained(&canon_repo, &canon_anc)?;
                current = canon_anc;
                current.push(seg);
                missing_parent = true;
            }
            Err(e) => return Err(PathSecurityError::Io(e.to_string())),
        }
    }

    if !missing_parent {
        let canon_parent =
            fs::canonicalize(&current).map_err(|e| PathSecurityError::Io(e.to_string()))?;
        ensure_contained(&canon_repo, &canon_parent)?;
        current = canon_parent;
    }

    let final_path = current.join(last);
    if !missing_parent {
        match fs::symlink_metadata(&final_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(PathSecurityError::SymlinkNotAllowed);
                }
                if !meta.is_file() {
                    return Err(PathSecurityError::NotAFile);
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(PathSecurityError::Io(e.to_string())),
        }
    }

    ensure_contained(&canon_repo, &final_path)?;
    Ok(final_path)
}

/// Resolves an untracked path inside `repo_path` for deletion without following a final symlink.
/// This allows removing a broken or external-pointing symlink entry itself while guaranteeing
/// every parent directory is strictly contained inside the repository.
pub fn resolve_repo_path_for_delete(
    repo_path: &str,
    rel_path: &str,
) -> Result<PathBuf, PathSecurityError> {
    let rel = validate_relative_path(rel_path)?;
    let canon_repo = canonicalize_repo_root(repo_path)?;

    let comps: Vec<std::ffi::OsString> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_os_string()),
            _ => None,
        })
        .collect();
    let (last, parents) = comps.split_last().ok_or(PathSecurityError::InvalidPath)?;

    let mut current = canon_repo.clone();
    for seg in parents {
        let next = current.join(seg);
        let meta = match fs::symlink_metadata(&next) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(PathSecurityError::NotFound),
            Err(e) => return Err(PathSecurityError::Io(e.to_string())),
        };
        if meta.file_type().is_symlink() {
            let canon_next =
                fs::canonicalize(&next).map_err(|_| PathSecurityError::EscapesRepository)?;
            ensure_contained(&canon_repo, &canon_next)?;
            current = canon_next;
        } else {
            current = next;
        }
    }

    let canon_parent =
        fs::canonicalize(&current).map_err(|e| PathSecurityError::Io(e.to_string()))?;
    ensure_contained(&canon_repo, &canon_parent)?;

    let target = canon_parent.join(last);
    ensure_contained(&canon_repo, &target)?;
    Ok(target)
}

/// Resolves a path strictly inside `repo_path` for launching in an external editor or file manager.
/// If the file no longer exists, falls back to the deepest existing contained parent directory.
pub fn resolve_repo_path_for_external_open(
    repo_path: &str,
    rel_path: &str,
) -> Result<PathBuf, PathSecurityError> {
    let rel = validate_relative_path(rel_path)?;
    let canon_repo = canonicalize_repo_root(repo_path)?;
    let (deepest_existing, _remaining) = check_existing_ancestor_symlinks(&canon_repo, &rel)?;
    ensure_contained(&canon_repo, &deepest_existing)?;
    Ok(deepest_existing)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub content_hash: u64,
}

/// Computes a fast non-cryptographic FNV-1a 64-bit fingerprint for external-modification detection.
pub fn fingerprint_bytes(bytes: &[u8], len: u64, modified: Option<SystemTime>) -> FileFingerprint {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    FileFingerprint {
        len,
        modified,
        content_hash: hash,
    }
}

pub fn fingerprint_file(path: &Path) -> io::Result<FileFingerprint> {
    let meta = fs::metadata(path)?;
    let bytes = fs::read(path)?;
    Ok(fingerprint_bytes(&bytes, meta.len(), meta.modified().ok()))
}

#[cfg(windows)]
fn replace_file_atomic(tmp_path: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(
            existing_file_name: *const u16,
            new_file_name: *const u16,
            flags: u32,
        ) -> i32;
    }

    let src: Vec<u16> = tmp_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst: Vec<u16> = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let ok = unsafe {
        MoveFileExW(
            src.as_ptr(),
            dst.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn replace_file_atomic(tmp_path: &Path, target: &Path) -> io::Result<()> {
    fs::rename(tmp_path, target)
}

/// Atomically writes `bytes` to `target` using a sibling temporary file, fsync,
/// permission preservation, and atomic rename/replace.
pub fn atomic_write_file(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = target.parent().ok_or_else(|| {
        io::Error::new(
            ErrorKind::InvalidInput,
            "target path has no parent directory",
        )
    })?;
    let existing_perms = fs::symlink_metadata(target).ok().map(|m| m.permissions());

    let pid = std::process::id();
    let (tmp_path, mut tmp_file) = {
        let mut attempt = 0u32;
        loop {
            let seq = TMP_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(".gitviewer_tmp_{pid}_{seq}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(f) => break (candidate, f),
                Err(e) if e.kind() == ErrorKind::AlreadyExists && attempt < 16 => {
                    attempt += 1;
                }
                Err(e) => return Err(e),
            }
        }
    };

    let write_res = (|| -> io::Result<()> {
        tmp_file.write_all(bytes)?;
        if let Some(perms) = existing_perms {
            tmp_file.set_permissions(perms)?;
        }
        tmp_file.sync_all()?;
        drop(tmp_file);
        replace_file_atomic(&tmp_path, target)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        let dir = std::env::temp_dir().join(format!(
            "git_diff_ui_repopath_{label}_{}_{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn validates_relative_paths_and_blocks_traversal_and_git_dir() {
        assert!(validate_relative_path("src/main.rs").is_ok());
        assert!(validate_relative_path(" leading space.txt").is_ok());
        assert!(validate_relative_path(".gitignore").is_ok());
        assert!(validate_relative_path(".github/workflows/ci.yml").is_ok());
        assert!(validate_relative_path("src/[id]/file[0].txt").is_ok());
        assert!(validate_relative_path("src/café_日本語.txt").is_ok());

        assert_eq!(
            validate_relative_path(""),
            Err(PathSecurityError::EmptyPath)
        );
        assert_eq!(
            validate_relative_path("a\0b.txt"),
            Err(PathSecurityError::NullByte)
        );
        assert_eq!(
            validate_relative_path("../secret.txt"),
            Err(PathSecurityError::InvalidPath)
        );
        assert_eq!(
            validate_relative_path("src/../../secret.txt"),
            Err(PathSecurityError::InvalidPath)
        );
        assert_eq!(
            validate_relative_path("/etc/passwd"),
            Err(PathSecurityError::InvalidPath)
        );
        assert_eq!(
            validate_relative_path(".git/config"),
            Err(PathSecurityError::ForbiddenGitMetadata)
        );
        assert_eq!(
            validate_relative_path("nested/.GIT/HEAD"),
            Err(PathSecurityError::ForbiddenGitMetadata)
        );
    }

    #[test]
    fn atomic_write_replaces_content_and_preserves_permissions() {
        let dir = make_temp_dir("atomic");
        let target = dir.join("script.sh");
        fs::write(&target, b"old\n").expect("write old");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        atomic_write_file(&target, b"new content\r\nline 2\r\n").expect("atomic write");
        assert_eq!(
            fs::read(&target).expect("read"),
            b"new content\r\nline 2\r\n"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        // No leftover temp files
        let entries: Vec<_> = fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn handles_symlinks_safely_for_read_write_and_delete() {
        use std::os::unix::fs::symlink;

        let repo_dir = make_temp_dir("sym_repo");
        let outside_dir = make_temp_dir("sym_outside");
        let outside_file = outside_dir.join("secret.txt");
        fs::write(&outside_file, b"TOP SECRET").expect("write outside");

        let inside_file = repo_dir.join("real.txt");
        fs::write(&inside_file, b"inside ok").expect("write inside");

        let escape_link = repo_dir.join("escape.txt");
        symlink(&outside_file, &escape_link).expect("symlink escape");

        let valid_link = repo_dir.join("inside_link.txt");
        symlink(&inside_file, &valid_link).expect("symlink inside");

        let broken_link = repo_dir.join("broken.txt");
        symlink(outside_dir.join("missing.txt"), &broken_link).expect("symlink broken");

        let escape_dir_link = repo_dir.join("ext_dir");
        symlink(&outside_dir, &escape_dir_link).expect("symlink ext dir");

        let repo = repo_dir.to_string_lossy().into_owned();

        // Read blocks escaping symlink and broken symlink, allows internal symlink
        assert_eq!(
            resolve_existing_repo_file(&repo, "escape.txt"),
            Err(PathSecurityError::EscapesRepository)
        );
        assert_eq!(
            resolve_existing_repo_file(&repo, "broken.txt"),
            Err(PathSecurityError::EscapesRepository)
        );
        assert_eq!(
            resolve_existing_repo_file(&repo, "ext_dir/secret.txt"),
            Err(PathSecurityError::EscapesRepository)
        );
        assert!(resolve_existing_repo_file(&repo, "inside_link.txt").is_ok());

        // Write blocks symlink targets and escaping parent symlinks
        assert_eq!(
            resolve_repo_path_for_write(&repo, "escape.txt"),
            Err(PathSecurityError::SymlinkNotAllowed)
        );
        assert_eq!(
            resolve_repo_path_for_write(&repo, "inside_link.txt"),
            Err(PathSecurityError::SymlinkNotAllowed)
        );
        assert_eq!(
            resolve_repo_path_for_write(&repo, "ext_dir/new.txt"),
            Err(PathSecurityError::EscapesRepository)
        );
        assert!(resolve_repo_path_for_write(&repo, "new_sub/file.txt").is_ok());

        // Delete allows removing broken/escape symlink itself, blocks escaping parent dir
        let del_target = resolve_repo_path_for_delete(&repo, "broken.txt").expect("delete target");
        assert!(del_target.ends_with("broken.txt"));
        assert_eq!(
            resolve_repo_path_for_delete(&repo, "ext_dir/secret.txt"),
            Err(PathSecurityError::EscapesRepository)
        );

        let _ = fs::remove_dir_all(&repo_dir);
        let _ = fs::remove_dir_all(&outside_dir);
    }

    #[test]
    fn fingerprint_detects_content_changes() {
        let dir = make_temp_dir("fp");
        let file = dir.join("a.txt");
        fs::write(&file, b"hello world").expect("write");
        let fp1 = fingerprint_file(&file).expect("fp1");
        fs::write(&file, b"hello worlD").expect("write2");
        let fp2 = fingerprint_file(&file).expect("fp2");
        assert_ne!(fp1.content_hash, fp2.content_hash);
        assert_ne!(fp1, fp2);
        let _ = fs::remove_dir_all(&dir);
    }
}
