Risk register, controls and action plan for IT governance, as a virtual machine that needs no internet.

## Install
1. Download `grc-dashboard-@VERSION@-amd64.iso` and `SHA256SUMS` and compare the checksum (Windows: `Get-FileHash`, Linux: `sha256sum -c --ignore-missing SHA256SUMS`).
2. Start a new VM from it: x86-64, 2 CPU, 2 GB memory, 20 GB disk, BIOS or UEFI, **Secure Boot off**. Answer the questions; you choose both passwords yourself.
3. Open `https://<ip>/` and sign in as `admin`.

Update of an existing VM, data stays: attach this ISO to the running VM, then `sudo mount /dev/sr0 /mnt` and `sudo /mnt/update/grc update`. Backup, restore and everything else: [README](https://github.com/vzeturn/grc-dashboard/blob/v@VERSION@/README.md).

| File | For |
|---|---|
| `grc-dashboard-@VERSION@-amd64.iso` | New VM, and update of an existing one |
| `grc-dashboard-@VERSION@-amd64.cdx.json` | Everything inside the ISO, with version, licence and source |

## Tested before publishing
Exactly this ISO, in virtual machines without internet, on BIOS (virtio) and on UEFI without Secure Boot (the virtual disk and network card of VMware, under QEMU): installation, first sign-in at the web page and the console, a risk entered, backup, restore, update from the ISO, restart. Not tested: ESXi and Hyper-V themselves, real hardware, the update from an older version (this is the first release; the update was run onto the same version), a restore on another VM.

## Known limits
- **Secure Boot must be off.**
- **Updates of Ubuntu do not arrive by themselves**, because the machine has no internet. Point apt at an internal mirror, or install a later ISO on a new VM and restore the backup.
- The certificate is made by the machine itself, so browsers warn until you replace it.
- The files have checksums and a GitHub attestation of their origin (`gh attestation verify <file> -R vzeturn/grc-dashboard`), but no signature of their own: there is no signing key for this repository.
- Not an official product of Ubuntu.

## Licences
The ISO contains unchanged packages of Ubuntu 24.04. Licence texts are on the machine in `/usr/share/doc/*/copyright`, those of the Rust libraries in `/usr/share/doc/grc-dashboard/THIRD-PARTY-NOTICES.txt`. The parts list links the source code of every Ubuntu package in exactly the version used; with a package name you also get it with `apt-get source`.
