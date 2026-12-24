# GRC Risk Dashboard

A small self-hosted risk register for one site: Rust, SQLite, one binary, and an offline installer ISO.

## Features
- Risk register with inherent and residual 5x5 scoring, NIST CSF function tagging
- Controls, action plan, overdue tracking, heat map, 12 month trend
- Excel import (all-or-nothing, with a check step) and export
- Roles: admin, owner, viewer, auditor. Append-only audit log
- HTTPS, Argon2 password hashing, account lockout, daily backup

## Install on a VM
Build or obtain `GRC-Installer.iso`, then create a VM: x86-64, 2 CPU, 2 GB RAM, 20 GB disk (8 GB minimum).
BIOS or UEFI. **Turn Secure Boot off.** Boot the ISO and answer the questions (static IP, passwords).
No Internet connection is needed. The chosen disk is erased.

Then open `https://<ip>/` and sign in as `admin`. The certificate is self-signed, so the browser warns
until you replace `/etc/grc/tls/cert.pem` and `key.pem` with a company certificate
(then `sudo systemctl restart grc`).

## Operations
| Task | How |
|---|---|
| Reset web password | on the VM console: `sudo grc-reset-admin` |
| Backups | daily 23:00 in `/var/lib/grc/backups` (30 kept). Copy them off the VM |
| Restore | `sudo systemctl stop grc`, copy a backup over `/var/lib/grc/grc.db`, delete `grc.db-wal` and `grc.db-shm`, `sudo chown grc:grc /var/lib/grc/grc.db`, `sudo systemctl start grc` |
| OS updates | the VM is offline: rebuild the ISO periodically, or point apt at an internal mirror |

## Build
On Ubuntu 24.04:

    cargo build --release
    sudo apt-get install debootstrap xorriso squashfs-tools grub-pc-bin grub-efi-amd64-bin mtools
    sudo iso/build.sh        # output: /var/tmp/grc-iso/GRC-Installer.iso

Local run without TLS, for development only:

    export GRC_DB=./dev.db GRC_INSECURE=1
    cargo run -- set-admin admin     # type a password, then Enter
    cargo run

## Note
The scoring scales and Excel layout are a generic starting point, not an official standard of any organization.
`GRC-Sample-Data.xlsx` contains invented example rows (set the owner to existing users before real use).
