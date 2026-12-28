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

/// Keeps every present file as *.previous and puts the new one in its place. A *.previous that is there already comes from an
/// interrupted update and is the version that worked, so it stays.
fn replace(from: &Path, root: &Path) -> Result<()> {
    for (name, folder, mode) in FILES {
        let (to, source) = (root.join(folder).join(name), from.join(name));
        let new = beside(&to, "new");
        fs::copy(&source, &new).with_context(|| format!("{}", source.display()))?;
        fs::set_permissions(&new, fs::Permissions::from_mode(*mode))?;
        let previous = beside(&to, "previous");
        if to.exists() && !previous.exists() { fs::copy(&to, previous)?; }
    }
    // Only renames from here on, so that no half-written program is left behind.
    for (name, folder, _) in FILES {
        let to = root.join(folder).join(name);
        fs::rename(beside(&to, "new"), to)?;
    }
    Ok(())
}

fn forget_previous(root: &Path) -> Result<()> {
    for (name, folder, _) in FILES {
        let previous = beside(&root.join(folder).join(name), "previous");
        if previous.exists() { fs::remove_file(previous)?; }
    }
    Ok(())
}

fn put_back(root: &Path) -> Result<()> {
    for (name, folder, _) in FILES {
        let to = root.join(folder).join(name);
        if beside(&to, "previous").exists() { fs::rename(beside(&to, "previous"), to)?; }
    }
    Ok(())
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
    if let Err(e) = replace(&from, root).and_then(|()| start()) {
        put_back(root)?;
        start().context("the previous version does not start either; see: journalctl -u grc")?;
        bail!("{e:#}. The previous version is running again");
    }
    forget_previous(root)?;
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
        replace(&iso, &root).unwrap();
        assert!(all(&root, "new"));
        assert_eq!(fs::metadata(root.join("usr/local/bin/grc")).unwrap().permissions().mode() & 0o777, 0o755);
        put_back(&root).unwrap();
        assert!(all(&root, "old"));
    }

    #[test]
    fn a_second_try_after_an_interruption_still_goes_back_to_the_old_version() {
        let (iso, root) = setup("again");
        replace(&iso, &root).unwrap();
        replace(&iso, &root).unwrap();
        put_back(&root).unwrap();
        assert!(all(&root, "old"));
        replace(&iso, &root).unwrap();
        forget_previous(&root).unwrap();
        put_back(&root).unwrap();
        assert!(all(&root, "new"));
    }

    #[test]
    fn an_incomplete_iso_changes_nothing() {
        let (iso, root) = setup("incomplete");
        fs::remove_file(iso.join("grc-backup.timer")).unwrap();
        assert!(replace(&iso, &root).is_err());
        assert!(all(&root, "old"));
    }
}
