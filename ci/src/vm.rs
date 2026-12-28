//! A virtual machine without internet, used as a person does: the screen is read, keys are pressed.
//! For Ubuntu 24.04 with /dev/kvm, Chrome and chromedriver, as on the runners of GitHub.
use crate::Res;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::{File, read, remove_file};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Address of the machine; port 8443 of this computer leads to its port 443, port 2222 to its port 22.
pub const ADDRESS: &str = "10.0.2.50";
const BROKEN: &[&str] = &["INSTALLATION STOPPED", "INSTALL FAILED", "Kernel panic", "emergency mode", "Dropping to a shell"];

pub struct Vm {
    folder: PathBuf,
    pictures: u32,
    child: Child,
    wire: BufReader<UnixStream>,
    letters: HashMap<u128, char>,
}

pub fn run(program: &str, args: &[&str]) -> Res<String> {
    let out = Command::new(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() { Ok(text) } else { Err(format!("{program}: {text}{}", String::from_utf8_lossy(&out.stderr)).into()) }
}

const PACKAGES: &[&str] = &["qemu-system-x86", "qemu-utils", "ovmf", "netpbm", "sshpass"];

pub fn prepare() -> Res<()> {
    run("sudo", &["apt-get", "update", "-q"])?;
    run("sudo", &[&["apt-get", "install", "-yq", "--no-install-recommends"], PACKAGES].concat())?;
    run("sudo", &["chmod", "666", "/dev/kvm"]).map(drop)
}

/// The one file of a release with this ending.
pub fn file(release: &str, ending: &str) -> Res<String> {
    let files = std::fs::read_dir(release)?.flatten().map(|e| e.path().display().to_string()).filter(|f| f.ends_with(ending));
    let [one] = &files.collect::<Vec<_>>()[..] else { return Err(format!("not exactly one *{ending} in {release}").into()) };
    Ok(one.clone())
}

/// Repeats a check until it is true; a connection that is not there yet counts as not true.
pub fn until(what: &str, seconds: u64, mut check: impl FnMut() -> Res<bool>) -> Res<()> {
    let end = Instant::now() + Duration::from_secs(seconds);
    loop {
        let last = check();
        if matches!(last, Ok(true)) {
            println!("ok  {what}");
            return Ok(());
        }
        if Instant::now() > end {
            return Err(format!("never true: {what}; last: {last:?}").into());
        }
        sleep(Duration::from_secs(2));
    }
}

/// Pixels of a letter (16 rows of 8) and the letter: those of the kernel, and those of the graphics card for BIOS machines.
fn font() -> Res<HashMap<u128, char>> {
    let source = run("gh", &["api", "-H", "Accept: application/vnd.github.raw", "repos/torvalds/linux/contents/lib/fonts/font_8x16.c?ref=v6.8"])?;
    let mut raw: Vec<u8> = source.lines().filter_map(|l| u8::from_str_radix(l.strip_prefix("\t0x")?.get(..2)?, 16).ok()).collect();
    if raw.len() != 4096 {
        return Err(format!("{} bytes of letters instead of 4096", raw.len()).into());
    }
    let card = read("/usr/share/seabios/vgabios-stdvga.bin")?;
    let second_letter = [0, 0, 0x7e, 0x81, 0xa5, 0x81, 0x81, 0xbd, 0x99, 0x81, 0x81, 0x7e, 0, 0, 0, 0];
    let start = card.windows(16).position(|w| w == second_letter).ok_or("no letters in the graphics card")? - 16;
    raw.extend(&card[start..start + 4096]);
    let letters = (0..512usize).filter(|c| (32..127).contains(&(c % 256)));
    letters.map(|c| Ok((u128::from_be_bytes(raw[c * 16..c * 16 + 16].try_into()?), (c % 256) as u8 as char))).collect()
}

impl Vm {
    pub fn start(folder: &str, firmware: &str, iso: &str) -> Res<Self> {
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder)?;
        let path = |name: &str| folder.join(name).display().to_string();
        run("qemu-img", &["create", "-q", "-f", "qcow2", &path("disk.qcow2"), "20G"])?;
        // restrict=on: the machine reaches nothing outside; only the two ports lead in.
        let mut args = format!("-accel kvm -cpu host -m 2048 -smp 2 -nodefaults -display none -vga std -qmp unix:{},server=on,wait=off \
            -netdev user,id=n,restrict=on,hostfwd=tcp:127.0.0.1:8443-{ADDRESS}:443,hostfwd=tcp:127.0.0.1:2222-{ADDRESS}:22 \
            -drive if=none,id=disk,file={},format=qcow2 -drive if=none,id=cd,media=cdrom,readonly=on,format=raw,file={iso} \
            -device ide-cd,drive=cd,bootindex=2", path("qmp"), path("disk.qcow2"));
        if firmware == "bios" {
            // As on Proxmox and KVM.
            args += " -machine q35 -device virtio-blk-pci,drive=disk,bootindex=1 -device virtio-net-pci,netdev=n";
        } else {
            // The virtual hardware of VMware; its pvscsi disk is left out because this firmware cannot start from it.
            let secure = firmware == "uefi-secure";
            let kind = if secure { ".ms" } else { "" };
            std::fs::copy(format!("/usr/share/OVMF/OVMF_VARS_4M{kind}.fd"), path("vars.fd"))?;
            args += if secure { " -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on" } else { " -machine q35" };
            args += &format!(" -drive if=pflash,unit=0,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M{kind}.fd \
                -drive if=pflash,unit=1,format=raw,file={} -device nvme,serial=1,drive=disk,bootindex=1 \
                -device vmxnet3,netdev=n", path("vars.fd"));
        }
        let child = Command::new("qemu-system-x86_64").args(args.split_whitespace()).spawn()?;
        let mut wire = None;
        for _ in 0..50 {
            sleep(Duration::from_millis(200));
            wire = UnixStream::connect(path("qmp")).ok();
            if wire.is_some() { break }
        }
        let mut vm = Self { child, wire: BufReader::new(wire.ok_or("the machine did not start")?), letters: font()?, pictures: 0, folder };
        vm.wire.read_line(&mut String::new())?;
        vm.command("qmp_capabilities", json!({}))?;
        Ok(vm)
    }

    fn command(&mut self, name: &str, arguments: Value) -> Res<()> {
        writeln!(self.wire.get_mut(), "{}", json!({"execute": name, "arguments": arguments}))?;
        loop {
            let mut line = String::new();
            if self.wire.read_line(&mut line)? == 0 {
                return Err("the machine has ended".into());
            }
            let answer: Value = serde_json::from_str(&line)?;
            if answer.get("return").is_some() { return Ok(()) }
            if answer.get("error").is_some() { return Err(line.into()) }
        }
    }

    pub fn remove_iso(&mut self) -> Res<()> {
        self.command("eject", json!({"device": "cd", "force": true}))
    }

    pub fn insert_iso(&mut self, iso: &str) -> Res<()> {
        self.command("blockdev-change-medium", json!({"device": "cd", "filename": iso, "format": "raw", "force": true}))
    }

    /// The text on the screen, line by line.
    pub fn screen(&mut self) -> Res<String> {
        let file = self.folder.join("screen.ppm");
        self.command("screendump", json!({"filename": file}))?;
        let raw = read(&file)?;
        let head = String::from_utf8_lossy(&raw[..40.min(raw.len())]).to_string();
        let size: Vec<usize> = head.split_whitespace().skip(1).take(2).map(str::parse).collect::<Result<_, _>>()?;
        let (width, height) = (size[0], size[1]);
        let pixels = &raw[raw.len() - width * height * 3..];
        let cell = if width == 720 { 9 } else { 8 }; // VGA text mode has a ninth, empty column
        let mut lines = vec![];
        for row in 0..height / 16 {
            let mut line = String::new();
            for column in 0..width / cell {
                let mut bits = 0u128;
                for y in row * 16..row * 16 + 16 {
                    for x in column * cell..column * cell + 8 {
                        bits = bits << 1 | u128::from(pixels[(y * width + x) * 3 + 1] > 90);
                    }
                }
                line.push(self.letter(bits));
            }
            lines.push(line.trim_end().to_string());
        }
        Ok(lines.join("\n").trim_end().to_string())
    }

    fn letter(&mut self, bits: u128) -> char {
        if let Some(c) = self.letters.get(&bits) { return *c }
        let near = self.letters.iter().min_by_key(|(k, c)| ((*k ^ bits).count_ones(), **c)).map_or(' ', |(_, c)| *c);
        self.letters.insert(bits, near);
        near
    }

    fn wait_for(&mut self, wanted: &str, seconds: u64, last_line: bool) -> Res<String> {
        let end = Instant::now() + Duration::from_secs(seconds);
        loop {
            let text = self.screen()?;
            let part = if last_line { text.lines().last().unwrap_or("") } else { &text };
            if part.contains(wanted) { return Ok(text) }
            if BROKEN.iter().any(|b| text.contains(b)) || Instant::now() > end {
                self.picture("failed")?;
                return Err(format!("not on the screen: {wanted:?}\n--- screen ---\n{text}").into());
            }
            sleep(Duration::from_millis(400));
        }
    }

    pub fn wait(&mut self, wanted: &str, seconds: u64) -> Res<String> {
        self.wait_for(wanted, seconds, false)
    }

    /// Waits until the last line asks the question, then types the answer and Enter.
    pub fn answer(&mut self, question: &str, text: &str) -> Res<()> {
        self.wait_for(question, 90, true)?;
        self.type_text(text)?;
        self.press("ret", false)
    }

    fn type_text(&mut self, text: &str) -> Res<()> {
        const SIGNS: &[(&str, &str)] = &[(" ", "spc"), ("-_", "minus"), ("=+", "equal"), (";:", "semicolon"), ("'\"", "apostrophe"), (",<", "comma"),
            (".>", "dot"), ("/?", "slash"), ("\\|", "backslash"), ("1!", "1"), ("2@", "2"), ("3#", "3"), ("4$", "4"), ("5%", "5"), ("7&", "7"), ("8*", "8"), ("9(", "9"), ("0)", "0")];
        for c in text.chars() {
            match SIGNS.iter().find(|(signs, _)| signs.contains(c)) {
                Some((signs, key)) => self.press(key, signs.len() > 1 && signs.ends_with(c))?,
                None => self.press(&c.to_lowercase().to_string(), c.is_uppercase())?,
            }
        }
        Ok(())
    }

    fn press(&mut self, key: &str, shift: bool) -> Res<()> {
        let keys: Vec<Value> = shift.then_some("shift").into_iter().chain([key]).map(|k| json!({"type": "qcode", "data": k})).collect();
        self.command("send-key", json!({"keys": keys, "hold-time": 15}))?;
        sleep(Duration::from_millis(50));
        Ok(())
    }

    pub fn picture(&mut self, name: &str) -> Res<()> {
        self.pictures += 1;
        self.screen()?;
        let out = File::create(self.folder.join(format!("{:02}-{name}.png", self.pictures)))?;
        Command::new("pnmtopng").arg("-quiet").arg(self.folder.join("screen.ppm")).stdout(out).status()?;
        println!("ok  screen: {name}");
        Ok(())
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for name in ["disk.qcow2", "vars.fd", "screen.ppm", "qmp"] {
            let _ = remove_file(self.folder.join(name));
        }
    }
}
