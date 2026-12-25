//! Files written whole or not at all, and only where they should be.
use hostdeck_core::{Error, ErrorCode, Result};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

fn outside() -> Error {
    Error::new(
        ErrorCode::PermissionDenied,
        "the path leads out of the folder",
    )
}

/// `relative` (with `/`) inside `root`. Refuses what leads out of it by name; links are checked by
/// [`check_links`].
pub fn join(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut out = root.to_path_buf();
    let mut parts = 0;
    for part in Path::new(relative).components() {
        match part {
            Component::Normal(name) => {
                // An alternate stream of NTFS.
                if name.to_string_lossy().contains(':') {
                    return Err(outside());
                }
                out.push(name);
                parts += 1;
            }
            Component::CurDir => {}
            _ => return Err(outside()),
        }
    }
    if parts == 0 {
        return Err(outside());
    }
    Ok(out)
}

/// Whether something is a symbolic link, or a junction on Windows.
pub fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        // Files of a cloud drive are reparse points too, but not links to another place.
        meta.file_type().is_symlink()
            || (meta.is_dir() && meta.file_attributes() & REPARSE_POINT != 0)
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

/// Refuses a path with a link between `root` and it, itself included.
pub fn check_links(root: &Path, path: &Path) -> Result<()> {
    let relative = path.strip_prefix(root).map_err(|_| outside())?;
    let mut at = root.to_path_buf();
    for part in relative.components() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if is_link(&meta) => return Err(outside()),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Through a partial file next to it, so that a failure never leaves half a file.
pub fn write(path: &Path, data: &[u8]) -> Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| Error::invalid("not a path of a file"))?;
    std::fs::create_dir_all(folder)?;
    let partial = folder.join(format!(".{}.hostdeck-partial", hostdeck_core::new_id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        if let Ok(old) = std::fs::metadata(path) {
            // The permissions of the file that is replaced.
            let _ = std::fs::set_permissions(&partial, old.permissions());
        }
        std::fs::rename(&partial, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    Ok(())
}

/// Missing or without anything in it.
pub fn is_free(path: &Path) -> Result<bool> {
    match std::fs::read_dir(path) {
        Ok(mut entries) => Ok(entries.next().is_none()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        let root = Path::new("/root");
        assert_eq!(
            join(root, "a/b.yaml").unwrap(),
            root.join("a").join("b.yaml")
        );
        for bad in ["../x", "a/../../x", "/etc/x", "", ".", "a:b", "C:/x"] {
            assert!(join(root, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (root, other) = (dir.path().join("root"), dir.path().join("other"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        check_links(&root, &root.join("new").join("a.yaml")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, root.join("link")).unwrap();
        #[cfg(windows)]
        {
            // A junction needs no privilege, unlike a symbolic link.
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(root.join("link"))
                .arg(&other)
                .output()
                .unwrap();
            assert!(made.status.success());
        }
        let error = check_links(&root, &root.join("link").join("a.yaml")).unwrap_err();
        assert_eq!(error.code, ErrorCode::PermissionDenied);
    }

    #[test]
    fn replaces_whole_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("deep").join("a.txt");
        write(&file, b"one").unwrap();
        write(&file, b"two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
        assert!(!is_free(dir.path()).unwrap());
        assert!(is_free(&dir.path().join("missing")).unwrap());
    }
}
