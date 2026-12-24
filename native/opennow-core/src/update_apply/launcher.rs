//! The single Windows executable: this launcher followed by the application's ZIP.
//!
//! It keeps the unpacked application in one fixed folder, so that pinned icons and the opennow://
//! link survive an update, and unpacks again only when its content differs.

use super::{InstallKind, archive, canonical_file};
use fs2::FileExt;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Says which content the folder holds and which executable unpacked it.
const RECORD: &str = "opennow-launcher.json";
const APPLICATION: &str = "bin/OpenNOW.exe";

#[derive(serde::Deserialize, serde::Serialize, PartialEq)]
struct Record {
    content: String,
    launcher: PathBuf,
}

/// Starts the application with the launcher's own arguments and returns its exit code.
///
/// The launcher stays until the application exits, because the update helper watches the process
/// that it started.
pub fn run() -> Result<i32, String> {
    let launcher = std::env::current_exe().map_err(|error| error.to_string())?;
    let home = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
    let root = unpack(&launcher, &PathBuf::from(home).join("OpenNOW App"))?;
    let status = Command::new(root.join(APPLICATION))
        .args(std::env::args_os().skip(1))
        .status()
        .map_err(|error| format!("OpenNOW could not start: {error}"))?;
    Ok(status.code().unwrap_or(1))
}

/// The single executable that unpacked this application, if one did.
pub(super) fn launcher_of(application: &Path) -> Option<PathBuf> {
    let root = application.parent()?.parent()?;
    read_record(root).map(|record| record.launcher)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) const MISSING_MESSAGE: &str = "The OpenNOW file you downloaded was moved or deleted, so it cannot be updated. Open it from its new place, or download OpenNOW again.";

/// Pinned icons start the unpacked application directly, so it can outlive the launcher.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(super) fn is_missing(application: &Path) -> bool {
    launcher_of(application).is_some_and(|launcher| canonical_file(&launcher).is_err())
}

fn unpack(launcher: &Path, home: &Path) -> Result<PathBuf, String> {
    let describe = |error: std::io::Error| format!("OpenNOW could not unpack itself: {error}");
    fs::create_dir_all(home).map_err(describe)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("launch.lock"))
        .map_err(describe)?;
    FileExt::lock_exclusive(&lock).map_err(describe)?;

    let root = home.join("app");
    let (content, files) = contents(launcher)?;
    let record = Record {
        content,
        launcher: launcher.to_path_buf(),
    };
    let current = read_record(&root).filter(|current| {
        current.content == record.content
            && files.iter().all(|(path, size)| {
                fs::metadata(root.join(path)).is_ok_and(|metadata| metadata.len() == *size)
            })
    });
    if let Some(current) = current {
        if current != record {
            super::atomic_json(&root.join(RECORD), &record)?;
        }
        return Ok(root);
    }

    // An interrupted start, or a copy that was still in use, can leave these behind.
    for entry in fs::read_dir(home).map_err(describe)?.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("new-") || name.starts_with("old-"))
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let suffix = format!("{:016x}", rand::random::<u64>());
    let new = home.join(format!("new-{suffix}"));
    archive::extract_zip(launcher, &new, false)?;
    super::atomic_json(&new.join(RECORD), &record)?;
    let old = home.join(format!("old-{suffix}"));
    if root.exists()
        && let Err(error) = rename_when_free(&root, &old)
    {
        let _ = fs::remove_dir_all(&new);
        // Another version is running. Starting it again brings its window to the front.
        return if root.join(APPLICATION).is_file() {
            Ok(root)
        } else {
            Err(describe(error))
        };
    }
    rename_when_free(&new, &root).map_err(describe)?;
    let _ = fs::remove_dir_all(old);
    Ok(root)
}

/// Windows refuses to move a folder while a file in it is open, which includes the moment in which
/// a virus scanner reads new files.
fn rename_when_free(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempts = 0;
    loop {
        match fs::rename(from, to) {
            Err(_) if attempts < 20 => attempts += 1,
            result => return result,
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Identifies the ZIP by its directory, which holds every file's name, size, and checksum.
fn contents(launcher: &Path) -> Result<(String, Vec<(PathBuf, u64)>), String> {
    let describe = |error: String| format!("This OpenNOW download is incomplete: {error}");
    let mut file = File::open(launcher).map_err(|error| describe(error.to_string()))?;
    let mut archive =
        zip::ZipArchive::new(&mut file).map_err(|error| describe(error.to_string()))?;
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .map_err(|error| describe(error.to_string()))?;
        if !entry.is_dir() {
            let name = entry.name().map_err(|error| describe(error.to_string()))?;
            files.push((archive::archive_path(&name)?, entry.size()));
        }
    }
    if !files.iter().any(|(path, _)| path == Path::new(APPLICATION)) {
        return Err(describe("the application is missing".to_owned()));
    }
    let start = archive.central_directory_start();
    drop(archive);
    file.seek(SeekFrom::Start(start))
        .map_err(|error| describe(error.to_string()))?;
    let mut directory = Vec::new();
    file.read_to_end(&mut directory)
        .map_err(|error| describe(error.to_string()))?;
    Ok((format!("{:x}", Sha256::digest(&directory)), files))
}

pub(super) fn validate(package: &Path) -> Result<(), String> {
    super::validate_executable_architecture(package, InstallKind::WindowsExecutable)?;
    contents(package).map(|_| ())
}

fn read_record(root: &Path) -> Option<Record> {
    let path = canonical_file(&root.join(RECORD)).ok()?;
    super::read_json(&path, 64 * 1024).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn launcher(path: &Path, files: &[(&str, &str)]) {
        let mut bytes = b"MZ the launcher itself".to_vec();
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, content) in files {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        bytes.extend(writer.finish().unwrap().into_inner());
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn unpacks_once_and_replaces_every_file_when_the_content_changes() {
        let directory = tempfile::tempdir().unwrap();
        let (exe, home) = (
            directory.path().join("a.exe"),
            directory.path().join("home"),
        );
        launcher(&exe, &[(APPLICATION, "one"), ("bin/gone.dll", "x")]);
        let root = unpack(&exe, &home).unwrap();
        assert_eq!(fs::read(root.join(APPLICATION)).unwrap(), b"one");
        assert_eq!(launcher_of(&root.join(APPLICATION)), Some(exe.clone()));

        // An Authenticode signature is appended to the file.
        let mut signed = fs::read(&exe).unwrap();
        signed.extend([0x30; 9000]);
        fs::write(directory.path().join("signed.exe"), signed).unwrap();
        contents(&directory.path().join("signed.exe")).unwrap();

        // Same size, so only unpacking again would change it back.
        fs::write(root.join(APPLICATION), "two").unwrap();
        assert_eq!(unpack(&exe, &home).unwrap(), root);
        assert_eq!(fs::read(root.join(APPLICATION)).unwrap(), b"two");

        launcher(&exe, &[(APPLICATION, "new")]);
        assert_eq!(unpack(&exe, &home).unwrap(), root);
        assert_eq!(fs::read(root.join(APPLICATION)).unwrap(), b"new");
        assert!(!root.join("bin/gone.dll").exists());
        let mut left: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["app", "launch.lock"]);
    }

    #[test]
    fn repairs_missing_files_and_follows_a_moved_executable() {
        let directory = tempfile::tempdir().unwrap();
        let (exe, home) = (
            directory.path().join("a.exe"),
            directory.path().join("home"),
        );
        launcher(&exe, &[(APPLICATION, "one"), ("bin/needed.dll", "x")]);
        let root = unpack(&exe, &home).unwrap();
        fs::remove_file(root.join("bin/needed.dll")).unwrap();
        fs::create_dir(home.join("new-interrupted")).unwrap();
        unpack(&exe, &home).unwrap();
        assert!(root.join("bin/needed.dll").is_file());
        assert!(!home.join("new-interrupted").exists());

        let moved = directory.path().join("b.exe");
        assert!(!is_missing(&root.join(APPLICATION)));
        fs::rename(&exe, &moved).unwrap();
        assert!(is_missing(&root.join(APPLICATION)));
        unpack(&moved, &home).unwrap();
        assert!(!is_missing(&root.join(APPLICATION)));
        assert_eq!(launcher_of(&root.join(APPLICATION)), Some(moved));
        assert!(!is_missing(&directory.path().join("other/bin/OpenNOW.exe")));
    }

    #[test]
    fn rejects_a_truncated_download_without_touching_the_unpacked_application() {
        let directory = tempfile::tempdir().unwrap();
        let (exe, home) = (
            directory.path().join("a.exe"),
            directory.path().join("home"),
        );
        launcher(&exe, &[(APPLICATION, "one")]);
        let root = unpack(&exe, &home).unwrap();
        let bytes = fs::read(&exe).unwrap();
        fs::write(&exe, &bytes[..bytes.len() - 30]).unwrap();
        assert!(unpack(&exe, &home).is_err());
        assert_eq!(fs::read(root.join(APPLICATION)).unwrap(), b"one");
        launcher(&exe, &[("bin/other.exe", "one")]);
        assert!(unpack(&exe, &home).unwrap_err().contains("incomplete"));
    }
}
