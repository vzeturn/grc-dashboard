use crate::Res;
use crate::browser::{Browser, request};
use crate::vm::{ADDRESS, Vm, file, until};
use serde_json::{Value, json};
use std::path::Path;

const URL: &str = "https://127.0.0.1:8443";
/// Of machines that live for minutes and are reached from this computer only.
const WEB: &str = "Test-only.4711-web";
const CONSOLE: &str = "Test-only.4711-console";

pub fn run(release: &str, firmware: &str, folder: &str) -> Res<()> {
    let iso = file(release, "-amd64.iso")?;
    let name = Path::new(&iso).file_name().unwrap_or_default().to_string_lossy().to_string();
    let version = name.strip_prefix("grc-dashboard-").and_then(|f| f.strip_suffix("-amd64.iso")).ok_or("the name of the ISO breaks the standard")?;
    let product = format!("grc-dashboard {version}");

    let mut vm = Vm::start(folder, firmware, &iso)?;
    vm.wait(&format!("{product}: installation"), 180)?;
    vm.answer("Install to disk number", "")?;
    vm.answer("Server name", "")?;
    vm.answer("Choose", "1")?;
    vm.answer("IP address", ADDRESS)?;
    vm.answer("Prefix length", "24")?;
    vm.answer("Gateway", "10.0.2.2")?;
    vm.answer("DNS server", "")?;
    vm.answer("Web admin password", WEB)?;
    vm.answer("Repeat", WEB)?;
    vm.answer("Console password", CONSOLE)?;
    vm.answer("Repeat", CONSOLE)?;
    vm.wait("Type ERASE", 30)?;
    vm.picture("installer-questions")?;
    vm.answer("Type ERASE", "ERASE")?;
    vm.wait("INSTALLATION COMPLETE", 900)?;
    vm.picture("installer-finished")?;
    vm.remove_iso()?;
    vm.answer("press Enter to reboot", "")?;

    vm.wait("Console user: grcadmin", 240)?; // the banner of the installed machine, not the end of the installer
    vm.wait(&format!("{product}   -   https://{ADDRESS}/"), 30)?;
    vm.picture("started-from-disk")?;
    until("the web page answers", 120, || Ok(request(&[&format!("{URL}/")], None)?.0 == 200))?;
    let web = Browser::start(folder)?;
    web.go(&format!("{URL}/"))?;
    web.sees(&product)?;
    web.picture("10-web-sign-in")?;
    web.fill("input[autocomplete=username]", "admin")?;
    web.fill("input[type=password]", WEB)?;
    web.click("button.primary")?;
    web.sees("admin (admin)")?;
    web.sees("Risk register")?;
    web.picture("11-web-first-sign-in")?;
    drop(web);

    let cookies = format!("{folder}/cookies");
    sign_in(&cookies)?;
    add(&cookies, "First risk")?;

    vm.answer("login:", "grcadmin")?;
    vm.answer("Password:", CONSOLE)?;
    vm.answer("grcadmin@grc-dashboard:", "sudo -v")?;
    vm.answer("password for grcadmin", CONSOLE)?;
    console(&mut vm, 1, &documented("Backup")?)?;
    // A file takes the place of the second disk.
    let disk = "truncate -s 64M disk ; sudo losetup /dev/loop7 disk ; ";
    console(&mut vm, 2, &format!("{disk}{}", documented("Copy them")?.replace("/dev/sdX", "/dev/loop7")))?;
    vm.picture("backup")?;
    add(&cookies, "Second risk")?;
    expect(&cookies, &["First risk", "Second risk"])?;
    let restore = documented("Restore")?;
    console(&mut vm, 3, &restore)?; // the name in the instructions is no real file: nothing may be lost
    until("a wrong file name changes nothing", 60, || expect(&cookies, &["First risk", "Second risk"]).map(|()| true))?;
    let newest = "/var/lib/grc/backups/$(sudo ls /var/lib/grc/backups | tail -n 1)";
    console(&mut vm, 4, &restore.replace("/var/lib/grc/backups/grc-YYYYMMDD-HHMMSS.db", newest))?;
    until("the backup is restored", 60, || expect(&cookies, &["First risk"]).map(|()| true))?;
    let folder_name = "$(sudo ls /var/lib/grc | grep before- | tail -n 1)";
    console(&mut vm, 5, &documented("Undo")?.replace("before-NUMBER", folder_name))?;
    until("the restore is undone", 60, || expect(&cookies, &["First risk", "Second risk"]).map(|()| true))?;

    vm.insert_iso(&iso)?;
    console(&mut vm, 6, &documented("Update")?)?;
    vm.picture("updated-from-iso")?;
    vm.remove_iso()?;
    until("the update kept data and session", 60, || expect(&cookies, &["First risk", "Second risk"]).map(|()| true))?;

    vm.answer("grcadmin@grc-dashboard:", "sudo reboot")?;
    until("the machine goes down", 60, || Ok(request(&["-m", "3", &format!("{URL}/")], None)?.0 == 0))?;
    vm.wait(&format!("{product}   -   https://{ADDRESS}/"), 180)?;
    vm.wait("login:", 60)?;
    vm.picture("after-restart")?;
    until("everything is there after the restart", 120, || {
        sign_in(&cookies)?;
        expect(&cookies, &["First risk", "Second risk"]).map(|()| true)
    })?;
    std::fs::remove_file(cookies)?;
    println!("PASSED {name} {firmware}");
    Ok(())
}

/// Types the commands into the console as the ordinary user and waits until they have ended well.
fn console(vm: &mut Vm, number: u32, commands: &str) -> Res<()> {
    let line = format!("clear; {} && echo DONE-$(({number} * 1001))", commands.replace('\n', " ; "));
    vm.answer("grcadmin@grc-dashboard:", &line)?;
    vm.wait(&format!("DONE-{}", number * 1001), 120).map(drop)
}

fn post(cookies: &str, path: &str, body: &Value) -> Res<Value> {
    let (status, text) = request(&["-b", cookies, "-c", cookies, "-H", "x-grc: 1", &format!("{URL}/api/{path}")], Some(body))?;
    if status == 200 { Ok(serde_json::from_str(&text)?) } else { Err(format!("{path}: {status} {text}").into()) }
}

fn sign_in(cookies: &str) -> Res<()> {
    post(cookies, "login", &json!({"username": "admin", "password": WEB})).map(drop)
}

fn add(cookies: &str, title: &str) -> Res<()> {
    let risk = json!({"code": "", "title": title, "owner": "admin", "il": 4, "ii": 4, "rl": 2, "ri": 2, "treatment": "Mitigate", "status": "Open"});
    post(cookies, "save/risks", &risk).map(drop)
}

fn expect(cookies: &str, wanted: &[&str]) -> Res<()> {
    let (_, text) = request(&["-b", cookies, &format!("{URL}/api/data")], None)?;
    let v: Value = serde_json::from_str(&text)?;
    let titles: Vec<&str> = v["risks"].as_array().ok_or(text.clone())?.iter().filter_map(|r| r["title"].as_str()).collect();
    if titles == wanted { Ok(()) } else { Err(format!("risks are {titles:?}").into()) }
}

/// The commands under this heading of README.md, so that the instructions themselves are tested.
fn documented(title: &str) -> Res<String> {
    let text = std::fs::read_to_string("README.md")?;
    let (_, after) = text.split_once(&format!("**{title}")).ok_or("heading")?;
    let lines = after.lines().skip_while(|l| !l.starts_with("    ")).take_while(|l| l.starts_with("    "));
    Ok(lines.map(|l| l.split(" #").next().unwrap_or(l).trim()).collect::<Vec<_>>().join("\n"))
}
