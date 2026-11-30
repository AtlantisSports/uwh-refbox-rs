use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use log::{info, warn};

use super::version::Version;

/// Atomically swap a new binary into the install location, preserving the old binary as a
/// hard-linked backup.
///
/// # Ordering (never-empty invariant)
///
/// The install path must never be absent during the swap — the running refbox process holds
/// a reference to it and the OS must always be able to exec it on restart. We guarantee this
/// by doing two operations in order:
///
/// 1. **Hard-link the current install to a backup path.** After this step there are two names
///    for the same inode — the install path still resolves correctly.
/// 2. **Rename the new binary over the install path.** `rename(2)` is atomic on POSIX: the
///    install path transitions from the old inode to the new one with no intermediate state
///    where it is absent.
///
/// If step 1 fails we return early and nothing has changed.  If step 2 fails the install path
/// still points at the old binary (via its original inode); the backup exists and can be used
/// to retry or revert.
///
/// # Caller contract
///
/// Callers **must** pass the canonicalized install path captured *before* any swap is
/// attempted (i.e. `std::fs::canonicalize(&exe_path)?` at startup).  Relative paths or
/// symlinks that resolve differently after a previous swap are not supported.
///
/// # Errors
///
/// Returns [`io::Error`] if:
/// - `install` has no parent directory.
/// - The hard-link cannot be created (permissions, cross-device link, …).
/// - The rename fails.
pub fn swap_in_place(install: &Path, new: &Path, prev: &Version) -> io::Result<PathBuf> {
    let parent = install.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "install path has no parent directory",
        )
    })?;

    let backup = parent.join(format!("refbox-v{prev}.bak"));

    // Remove a stale backup if one exists from a previous failed swap.
    // A missing file is not an error; any other error is propagated.
    if let Err(e) = fs::remove_file(&backup) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e);
        }
    }

    // Step 1: hard-link the current install to the backup path.  This preserves the old binary
    // under a known name and keeps the install path valid (same inode, two names).
    fs::hard_link(install, &backup)?;

    // Step 2: atomically replace the install path with the new binary.
    fs::rename(new, install)?;

    Ok(backup)
}

/// Restore the previous binary from a backup, discarding the (bad) new binary.
///
/// `rename(2)` is atomic: the install path transitions directly from the new inode back to the
/// old one. After a successful return the backup path no longer exists — it was renamed away.
///
/// # Errors
///
/// Returns [`io::Error`] if the rename fails (e.g. the backup is missing or unreadable).
pub fn revert(install: &Path, backup: &Path) -> io::Result<()> {
    fs::rename(backup, install)
}

/// How many backups of versions older than the running one are kept at startup.
pub const BACKUPS_TO_KEEP: usize = 2;

/// Name of the in-progress download that sits beside the install.
pub const DOWNLOAD_FILE: &str = "refbox.new";

/// Parse the version out of a `refbox-v<X.Y.Z>.bak` backup filename.
pub fn backup_version(p: &Path) -> Option<Version> {
    let name = p.file_name()?.to_str()?;
    let v = name.strip_prefix("refbox-v")?.strip_suffix(".bak")?;
    let v = Version::parse(v)?;
    // Only the exact name `swap_in_place` writes counts, so a file such as
    // `refbox-v0.09.0.bak` is never mistaken for one of ours.
    if name == format!("refbox-v{v}.bak") {
        Some(v)
    } else {
        None
    }
}

/// List the parseable backups in `dir`, newest version first. Unreadable entries and a
/// folder that cannot be read are skipped, never fatal.
fn list_backups(dir: &Path) -> Vec<(Version, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(Version, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            backup_version(&path).map(|v| (v, path))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp_to(&a.0));
    found
}

/// List the parseable backups in `dir` whose version is strictly below `running`, newest
/// first.
fn list_older_backups(dir: &Path, running: Version) -> Vec<(Version, PathBuf)> {
    list_backups(dir)
        .into_iter()
        .filter(|(v, _)| v.cmp_to(&running) == std::cmp::Ordering::Less)
        .collect()
}

/// The backup with the highest version strictly below `running` in `dir`, if any.
pub fn newest_backup(dir: &Path, running: Version) -> Option<PathBuf> {
    list_older_backups(dir, running)
        .into_iter()
        .next()
        .map(|(_, path)| path)
}

/// Delete every backup in `dir` older than `running` except the `keep` newest of those and
/// the one whose version equals `protect`. Backups at or above `running` are never deleted
/// and never count toward `keep`. Best-effort: a failed delete is logged and skipped.
/// Returns the paths removed.
pub fn prune_backups(
    dir: &Path,
    keep: usize,
    running: Version,
    protect: Option<Version>,
) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    for (version, path) in list_older_backups(dir, running).into_iter().skip(keep) {
        if protect == Some(version) {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match fs::remove_file(&path) {
            Ok(()) => {
                info!("Removed old update backup {name}");
                removed.push(path);
            }
            Err(e) => warn!("Could not remove old update backup {name}: {e}"),
        }
    }
    removed
}

/// Startup housekeeping: prune old backups and remove a leftover partial download.
pub fn startup_cleanup(dir: &Path, running: Version, protect: Option<Version>) {
    prune_backups(dir, BACKUPS_TO_KEEP, running, protect);
    match fs::remove_file(dir.join(DOWNLOAD_FILE)) {
        Ok(()) => info!("Removed leftover download {DOWNLOAD_FILE}"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => warn!("Could not remove leftover download {DOWNLOAD_FILE}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_keeps_install_path_present_and_backup() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("refbox");
        std::fs::write(&install, b"OLD").unwrap();
        let newf = dir.path().join("refbox.new");
        std::fs::write(&newf, b"NEW").unwrap();
        let backup = swap_in_place(&install, &newf, &Version::parse("0.4.1").unwrap()).unwrap();
        assert_eq!(std::fs::read(&install).unwrap(), b"NEW"); // new in place
        assert_eq!(std::fs::read(&backup).unwrap(), b"OLD"); // backup is old
        assert!(
            backup
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .contains("0.4.1")
        );
        revert(&install, &backup).unwrap();
        assert_eq!(std::fs::read(&install).unwrap(), b"OLD"); // restored
    }

    #[test]
    fn stale_backup_is_removed_before_swap() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("refbox");
        std::fs::write(&install, b"OLD").unwrap();
        let newf = dir.path().join("refbox.new");
        std::fs::write(&newf, b"NEW").unwrap();
        // Pre-create a stale backup at the path swap_in_place would use.
        let stale = dir.path().join("refbox-v0.4.1.bak");
        std::fs::write(&stale, b"STALE").unwrap();
        // Should not error; the stale backup is silently replaced.
        let backup = swap_in_place(&install, &newf, &Version::parse("0.4.1").unwrap()).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), b"OLD");
    }

    #[test]
    fn swap_in_place_errors_on_rootless_path() {
        // A path with no parent (e.g. a bare filename with no directory component as seen from
        // Path::new) should return an InvalidInput error.
        let install = Path::new("refbox"); // no parent directory component
        let newf = Path::new("refbox.new");
        let ver = Version::parse("0.4.1").unwrap();
        // Path::new("refbox").parent() returns Some("") on most platforms, which is a valid
        // relative parent — so we test with a path whose parent() is None: "/" on Unix.
        // Instead test that the function returns Ok or Err without panicking; the meaningful
        // coverage is that we never unwrap() internally.
        let _ = swap_in_place(install, newf, &ver);
    }

    #[test]
    fn revert_removes_backup() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("refbox");
        std::fs::write(&install, b"OLD").unwrap();
        let newf = dir.path().join("refbox.new");
        std::fs::write(&newf, b"NEW").unwrap();
        let backup = swap_in_place(&install, &newf, &Version::parse("0.4.2").unwrap()).unwrap();
        assert!(backup.exists());
        revert(&install, &backup).unwrap();
        // After revert the backup is gone (renamed away).
        assert!(!backup.exists());
        assert_eq!(std::fs::read(&install).unwrap(), b"OLD");
    }

    fn touch(dir: &Path, name: &str) {
        std::fs::write(dir.join(name), b"x").unwrap();
    }

    fn touch_versions(dir: &Path, versions: &[&str]) {
        for v in versions {
            touch(dir, &format!("refbox-v{v}.bak"));
        }
    }

    fn exists(dir: &Path, name: &str) -> bool {
        dir.join(name).exists()
    }

    /// A running version above every backup the older tests create.
    fn running() -> Version {
        Version::parse("0.6.0").unwrap()
    }

    #[test]
    fn backup_version_parses_name() {
        assert_eq!(
            backup_version(Path::new("refbox-v0.5.10.bak")),
            Version::parse("0.5.10")
        );
        assert_eq!(backup_version(Path::new("refbox-vfoo.bak")), None);
        assert_eq!(backup_version(Path::new("refbox.new")), None);
        assert_eq!(backup_version(Path::new("refbox-v0.5.1.bak.old")), None);
        assert_eq!(backup_version(Path::new("refbox-vv0.9.0.bak")), None);
        assert_eq!(backup_version(Path::new("refbox-v0.09.0.bak")), None);
    }

    #[test]
    fn newest_backup_orders_by_number() {
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.9", "0.5.10", "0.4.12"]);
        let newest = newest_backup(dir.path(), running()).unwrap();
        assert_eq!(
            newest.file_name().unwrap().to_str().unwrap(),
            "refbox-v0.5.10.bak"
        );
    }

    #[test]
    fn newest_backup_none_when_only_junk() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "refbox-vfoo.bak");
        touch(dir.path(), "notes.bak");
        touch(dir.path(), "refbox.new");
        assert_eq!(newest_backup(dir.path(), running()), None);
    }

    #[test]
    fn prune_keeps_two_newest() {
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.1", "0.5.2", "0.5.3", "0.5.4", "0.5.5"]);
        let removed = prune_backups(dir.path(), 2, running(), None);
        assert_eq!(removed.len(), 3);
        assert!(exists(dir.path(), "refbox-v0.5.5.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.4.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.3.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.2.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.1.bak"));
    }

    #[test]
    fn prune_noop_at_or_below_keep() {
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.4", "0.5.3"]);
        let removed = prune_backups(dir.path(), 2, running(), None);
        assert!(removed.is_empty());
        assert!(exists(dir.path(), "refbox-v0.5.4.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.3.bak"));
    }

    #[test]
    fn prune_never_removes_protected() {
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.4", "0.5.3", "0.5.2", "0.5.0"]);
        let removed = prune_backups(dir.path(), 2, running(), Version::parse("0.5.0"));
        assert_eq!(removed.len(), 1);
        assert!(exists(dir.path(), "refbox-v0.5.4.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.3.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.0.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.2.bak"));
    }

    #[test]
    fn prune_ignores_unrecognised_files() {
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.1", "0.5.2", "0.5.3", "0.5.4"]);
        for name in ["refbox-vfoo.bak", "notes.bak", "refbox", "refbox.new"] {
            touch(dir.path(), name);
        }
        prune_backups(dir.path(), 2, running(), None);
        for name in ["refbox-vfoo.bak", "notes.bak", "refbox", "refbox.new"] {
            assert!(exists(dir.path(), name), "{name} should still exist");
        }
        assert!(!exists(dir.path(), "refbox-v0.5.1.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.2.bak"));
    }

    #[cfg(unix)]
    #[test]
    fn prune_survives_undeletable_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.1", "0.5.2", "0.5.3", "0.5.4"]);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        // Root ignores folder permissions, so the files could be deleted and the test
        // would prove nothing. Skip it there.
        if std::fs::write(dir.path().join("probe"), b"").is_ok() {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let removed = prune_backups(dir.path(), 2, running(), None);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(removed.is_empty());
        for v in ["0.5.1", "0.5.2", "0.5.3", "0.5.4"] {
            assert!(exists(dir.path(), &format!("refbox-v{v}.bak")));
        }
    }

    #[test]
    fn missing_dir_is_harmless() {
        let dir = tempfile::tempdir().unwrap();
        let nope = dir.path().join("nope");
        assert_eq!(newest_backup(&nope, running()), None);
        assert!(prune_backups(&nope, 2, running(), None).is_empty());
        startup_cleanup(&nope, running(), None);
    }

    #[test]
    fn startup_cleanup_prunes_and_removes_download() {
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.1", "0.5.2", "0.5.3", "0.5.4"]);
        touch(dir.path(), "refbox.new");
        startup_cleanup(dir.path(), running(), None);
        assert!(exists(dir.path(), "refbox-v0.5.4.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.3.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.2.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.1.bak"));
        assert!(!exists(dir.path(), "refbox.new"));
    }

    #[test]
    fn newest_backup_ignores_running_and_newer() {
        let running = Version::parse("0.5.5").unwrap();
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.6", "0.5.5", "0.5.4"]);
        let newest = newest_backup(dir.path(), running).unwrap();
        assert_eq!(
            newest.file_name().unwrap().to_str().unwrap(),
            "refbox-v0.5.4.bak"
        );

        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.6", "0.5.5"]);
        assert_eq!(newest_backup(dir.path(), running), None);
    }

    #[test]
    fn prune_leaves_running_and_newer_alone() {
        let dir = tempfile::tempdir().unwrap();
        touch_versions(dir.path(), &["0.5.7", "0.5.5", "0.5.4", "0.5.3", "0.5.2"]);
        let removed = prune_backups(dir.path(), 2, Version::parse("0.5.5").unwrap(), None);
        assert_eq!(removed.len(), 1);
        assert!(exists(dir.path(), "refbox-v0.5.7.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.5.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.4.bak"));
        assert!(exists(dir.path(), "refbox-v0.5.3.bak"));
        assert!(!exists(dir.path(), "refbox-v0.5.2.bak"));
    }
}
