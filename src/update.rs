//! `grc update`, started from the attached ISO: replaces the programs of an installed machine and leaves data, users,
//! network and certificate alone. The previous programs come back when the new ones do not start.
use anyhow::{bail, ensure, Context, Result};
use std::{fs, os::unix::fs::PermissionsExt, path::{Path, PathBuf}, process::Command, time::Duration};

/// Name on the ISO, folder on the machine, rights.
const FILES: &[(&str, &str, u32)] = &[
    ("grc", "usr/local/bin", 0o755),
    ("grc-cert", "usr/local/sbin", 0o755),
    ("grc-reset-admin", "usr/local/sbin", 0o755),
    ("grc.service", "etc/systemd/system", 0o644),
    ("grc-cert.service", "etc/systemd/system", 0o644),
    ("grc-backup.service", "etc/systemd/system", 0o644),
    ("grc-backup.timer", "etc/systemd/system", 0o644),
];

fn call(program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program).args(args).status().with_context(|| program.to_string())?;
    ensure!(status.success(), "{program} {} failed", args.join(" "));
    Ok(())
}

fn beside(file: &Path, ending: &str) -> PathBuf {
    PathBuf::from(format!("{}.{ending}", file.display()))
}

/// The content is on the disk before the caller goes on.
fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::copy(from, to).with_context(|| format!("copying {}", from.display()))?;
    Ok(fs::File::open(to)?.sync_all()?)
}

fn any(root: &Path, ending: &str) -> bool {
    FILES.iter().any(|(name, folder, _)| beside(&root.join(folder).join(name), ending).exists())
}

fn remove(root: &Path, endings: &[&str]) -> Result<()> {
    for (name, folder, _) in FILES {
        for ending in endings {
            let file = beside(&root.join(folder).join(name), ending);
            if file.exists() { fs::remove_file(file)?; }
        }
    }
    Ok(())
}

/// Puts the new files beside the present ones and keeps the present ones as *.previous; nothing in use changes. A *.previous that
/// is there already comes from an interrupted update and is the version that worked, so it stays. It gets this name only when
/// it is complete.
fn prepare(from: &Path, root: &Path) -> Result<()> {
    for (name, folder, mode) in FILES {
        let to = root.join(folder).join(name);
        let new = beside(&to, "new");
        copy(&from.join(name), &new)?;
        fs::set_permissions(&new, fs::Permissions::from_mode(*mode))?;
        let (previous, half) = (beside(&to, "previous"), beside(&to, "previous-half"));
        if to.exists() && !previous.exists() {
            copy(&to, &half)?;
            fs::rename(half, previous)?;
        }
    }
    Ok(())
}

/// Only renames, so that no half-written program is ever in use.
fn swap(root: &Path) -> Result<()> {
    for (name, folder, _) in FILES {
        let to = root.join(folder).join(name);
        fs::rename(beside(&to, "new"), to)?;
    }
    Ok(())
}

/// The program comes last, so that an interruption here is not taken for a finished update.
fn put_back(root: &Path) -> Result<()> {
    for (name, folder, _) in FILES.iter().rev() {
        let to = root.join(folder).join(name);
        if beside(&to, "previous").exists() { fs::rename(beside(&to, "previous"), to)?; }
    }
    remove(root, &["new"])
}

/// The running service was started from the program that is installed now, so an interrupted update had got as far as that.
fn installed_program_runs() -> bool {
    let pid = Command::new("systemctl").args(["show", "-p", "MainPID", "--value", "grc.service"]).output();
    let pid = pid.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    // The kernel adds "(deleted)" to the name of a program that was replaced after its start.
    fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe == Path::new("/usr/local/bin/grc"))
        && std::net::TcpStream::connect("127.0.0.1:443").is_ok()
}

/// The service answers on its port and is still the same process ten seconds later.
fn start() -> Result<()> {
    call("systemctl", &["daemon-reload"])?;
    call("systemctl", &["restart", "grc.service"])?;
    let process = || Command::new("systemctl").args(["show", "-p", "MainPID", "--value", "grc.service"]).output().map(|o| o.stdout);
    for _ in 0..30 {
        std::thread::sleep(Duration::from_secs(1));
        if std::net::TcpStream::connect("127.0.0.1:443").is_ok() {
            let first = process()?;
            std::thread::sleep(Duration::from_secs(10));
            ensure!(process()? == first && std::net::TcpStream::connect("127.0.0.1:443").is_ok(), "the service does not stay up");
            return Ok(());
        }
    }
    bail!("the service does not answer")
}

pub fn run() -> Result<()> {
    let from = std::env::current_exe()?.parent().context("folder of the update")?.to_path_buf();
    let folder = from.to_str().context("folder of the update")?;
    ensure!(Path::new("/var/lib/grc/grc.db").exists() && from.join("SHA256SUMS").exists(),
        "run this on an installed machine, from the ISO: sudo mount /dev/sr0 /mnt && sudo /mnt/update/grc update");
    call("sh", &["-c", "cd \"$1\" && sha256sum --quiet -c SHA256SUMS", "sh", folder]).context("the ISO is damaged or this is not root; nothing was changed")?;
    println!("Saving the data before the update:");
    call("runuser", &["-u", "grc", "--", "env", "GRC_DB=/var/lib/grc/grc.db", "/usr/local/bin/grc", "backup", "/var/lib/grc/backups"])?;
    let root = Path::new("/");
    if any(root, "previous") && !any(root, "new") && installed_program_runs() { remove(root, &["previous"])?; }
    let interrupted = any(root, "previous");
    if let Err(e) = prepare(&from, root) {
        if !interrupted { remove(root, &["new", "previous", "previous-half"])?; }
        bail!("{e:#}. The installed version was not changed");
    }
    if let Err(e) = swap(root).and_then(|()| start()) {
        put_back(root)?;
        start().context("the previous version does not start either; see: journalctl -u grc")?;
        bail!("{e:#}. The previous version is running again");
    }
    remove(root, &["previous", "previous-half"])?;
    let banner = fs::read_to_string("/etc/issue").unwrap_or_default();
    let rest = banner.split_once('\n').map_or("", |(_, rest)| rest);
    fs::write("/etc/issue", format!("{}   -   https://\\4/\n{rest}", crate::PRODUCT))?;
    println!("Updated to {}. Data, users, network and certificate are unchanged.", crate::PRODUCT);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("grc-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (iso, root) = (base.join("iso"), base.join("root"));
        fs::create_dir_all(&iso).unwrap();
        for (name, folder, _) in FILES {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(iso.join(name), "new").unwrap();
            fs::write(root.join(folder).join(name), "old").unwrap();
        }
        (iso, root)
    }
    fn all(root: &Path, text: &str) -> bool {
        FILES.iter().all(|(name, folder, _)| fs::read_to_string(root.join(folder).join(name)).unwrap() == text)
    }

    #[test]
    fn new_files_replace_the_old_ones_and_go_back() {
        let (iso, root) = setup("replace");
        prepare(&iso, &root).unwrap();
        swap(&root).unwrap();
        assert!(all(&root, "new"));
        assert_eq!(fs::metadata(root.join("usr/local/bin/grc")).unwrap().permissions().mode() & 0o777, 0o755);
        put_back(&root).unwrap();
        assert!(all(&root, "old"));
    }

    #[test]
    fn a_second_try_after_an_interruption_still_goes_back_to_the_old_version() {
        let (iso, root) = setup("again");
        prepare(&iso, &root).unwrap();
        swap(&root).unwrap();
        prepare(&iso, &root).unwrap();
        swap(&root).unwrap();
        put_back(&root).unwrap();
        assert!(all(&root, "old"));
        prepare(&iso, &root).unwrap();
        swap(&root).unwrap();
        remove(&root, &["previous"]).unwrap();
        put_back(&root).unwrap();
        assert!(all(&root, "new"));
    }

    #[test]
    fn an_incomplete_iso_changes_nothing() {
        let (iso, root) = setup("incomplete");
        fs::remove_file(iso.join("grc-backup.timer")).unwrap();
        assert!(prepare(&iso, &root).is_err());
        assert!(all(&root, "old"));
    }

    #[test]
    fn a_half_written_copy_of_the_old_program_is_never_put_back() {
        let (iso, root) = setup("half");
        fs::write(root.join("usr/local/bin/grc.previous-half"), "ol").unwrap();
        put_back(&root).unwrap();
        assert!(all(&root, "old"));
        prepare(&iso, &root).unwrap();
        swap(&root).unwrap();
        put_back(&root).unwrap();
        assert!(all(&root, "old") && !any(&root, "new") && !any(&root, "previous"));
    }

    #[test]
    fn a_failure_halfway_through_the_renames_goes_back_completely() {
        let (iso, root) = setup("halfway");
        prepare(&iso, &root).unwrap();
        fs::remove_file(root.join("etc/systemd/system/grc.service.new")).unwrap();
        assert!(swap(&root).is_err());
        put_back(&root).unwrap();
        assert!(all(&root, "old") && !any(&root, "new"));
    }
}
