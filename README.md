# GRC Risk Dashboard

A small self-hosted risk register for one site: Rust, SQLite, one binary, and an offline installer ISO.

> New work goes into [SR Ops Center](https://github.com/vzeturn/sr-ops-center): devices, incidents and risks in one program for
> Windows Server. It can take over the data of this dashboard.

## Download and install
**[Download the latest release](https://github.com/vzeturn/grc-dashboard/releases/latest)**: take
`grc-dashboard-<version>-amd64.iso` and `SHA256SUMS`. No Internet connection is needed on the VM.

1. **Check the file.** Windows: `Get-FileHash grc-dashboard-*.iso` must show the value in `SHA256SUMS`.
   Linux: `sha256sum -c --ignore-missing SHA256SUMS`
2. **Make a VM:** x86-64, 2 CPU, 2 GB RAM, 20 GB disk (8 GB minimum), BIOS or UEFI. **Turn Secure Boot off.** Boot the ISO and
   answer the questions: disk, name, network, and two passwords that you choose yourself. The chosen disk is erased.
   The installer has a US keyboard: letters and digits in the passwords avoid surprises.
3. **First sign-in:** open `https://<ip>/`, accept the warning about the certificate and sign in as `admin`.

**Update an existing VM**, data stays: take a snapshot, attach the ISO of the new version to the running VM, sign in on its
console as `grcadmin` and run

    sudo mount /dev/sr0 /mnt
    sudo /mnt/update/grc update

It saves the data first and brings the previous version back if the new one does not start. Ubuntu itself is not updated.

Names of files and versions: [RELEASE-NAMING.md](https://github.com/vzeturn/kuma-dash/blob/main/docs/RELEASE-NAMING.md).

## Features
- Risk register with inherent and residual 5x5 scoring, NIST CSF function tagging
- Controls, action plan, overdue tracking, heat map, 12 month trend
- Excel import (all-or-nothing, with a check step) and export
- Roles: admin, owner, viewer, auditor. Append-only audit log
- HTTPS, Argon2 password hashing, account lockout, daily backup

## Operations
| Task | How |
|---|---|
| Reset web password | on the VM console: `sudo grc-reset-admin` |
| Own certificate | replace `/etc/grc/tls/cert.pem` and `key.pem`, then `sudo systemctl restart grc`. Until then browsers warn |
| OS updates | the VM is offline: point apt at an internal mirror, or install a later ISO on a new VM and restore the backup there |

**Backup:** daily at 23:00 in `/var/lib/grc/backups`, the last 30 are kept. One more, now:

    sudo systemctl start grc-backup
    sudo ls -l /var/lib/grc/backups

**Copy them off the VM:** they are lost together with it, so back up the whole VM in your hypervisor too. To carry them to
another machine, attach a second virtual disk (`lsblk` shows its name; the first line erases it):

    sudo mkfs.ext4 -L grcbackup /dev/sdX
    sudo mount LABEL=grcbackup /mnt && sudo sh -c "cp /var/lib/grc/backups/*.db /mnt/ && ls -l /mnt && umount /mnt"

**Restore** one of them; put its name in the first line. If the file is missing, nothing is changed. The present data is not
deleted but kept in a folder `before-...`, whose name the last line shows. If the disk is full, nothing is changed either; remove
`/var/lib/grc/restore.db` then:

    file=/var/lib/grc/backups/grc-YYYYMMDD-HHMMSS.db
    old=/var/lib/grc/before-$(date +%s)
    sudo test -f $file && sudo install -o grc -g grc -m 600 $file /var/lib/grc/restore.db && sudo systemctl stop grc && sudo mkdir -m 700 $old && sudo sh -c "mv /var/lib/grc/grc.db* $old/" && sudo mv /var/lib/grc/restore.db /var/lib/grc/grc.db
    sudo systemctl start grc
    sudo ls /var/lib/grc

**Undo a restore**, with the name of that folder in the first line:

    old=/var/lib/grc/before-NUMBER
    now=/var/lib/grc/undone-$(date +%s)
    sudo test -f $old/grc.db && sudo systemctl stop grc && sudo mkdir -m 700 $now && sudo sh -c "mv /var/lib/grc/grc.db* $now/ && mv $old/grc.db* /var/lib/grc/"
    sudo systemctl start grc

## Build
On Ubuntu 24.04, output in `dist`:

    sudo apt-get install debootstrap xorriso squashfs-tools grub-pc-bin grub-efi-amd64-bin mtools
    cargo build --release --locked
    cargo build --locked --manifest-path ci/Cargo.toml
    mkdir -p dist && cargo metadata --locked --format-version 1 > dist/cargo.json
    sudo iso/build.sh dist

Local run without TLS, for development only:

    export GRC_DB=./dev.db GRC_INSECURE=1
    cargo run -- set-admin admin     # type a password, then Enter
    cargo run

## Note
The scoring scales and Excel layout are a generic starting point, not an official standard of any organization.
`GRC-Sample-Data.xlsx` contains invented example rows (set the owner to existing users before real use).
