//! What is inside, and under which licence.
use crate::Res;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{read_dir, read_to_string};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The libraries that end up in the program, without those that only build or test it.
fn crates(file: &str) -> Res<Vec<Value>> {
    let data: Value = serde_json::from_str(&read_to_string(file)?)?;
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let nodes: HashMap<String, Value> = list(&data["resolve"]["nodes"]).into_iter().map(|n| (text(&n, "id"), n)).collect();
    let root = text(&data["resolve"], "root");
    let (mut todo, mut seen) = (vec![root.clone()], BTreeSet::new());
    while let Some(id) = todo.pop() {
        if seen.insert(id.clone()) {
            let linked = |d: &Value| list(&d["dep_kinds"]).iter().any(|k| k["kind"].is_null());
            todo.extend(list(&nodes[&id]["deps"]).iter().filter(|d| linked(d)).map(|d| text(d, "pkg")));
        }
    }
    seen.remove(&root);
    let mut found: Vec<Value> = list(&data["packages"]).into_iter().filter(|p| seen.contains(&text(p, "id"))).collect();
    found.sort_by_key(|p| (text(p, "name"), text(p, "version")));
    Ok(found)
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

pub fn notices(cargo: &str) -> Res<()> {
    println!("The program contains these Rust libraries. Their licence texts follow each name.");
    for p in crates(cargo)? {
        let (name, version) = (text(&p, "name"), text(&p, "version"));
        println!("\n{}\n{name} {version}\nLicence: {}", "=".repeat(100), p["license"].as_str().unwrap_or("see text"));
        println!("Source:  https://crates.io/crates/{name}/{version}");
        let manifest = PathBuf::from(text(&p, "manifest_path"));
        let mut files: Vec<PathBuf> = read_dir(manifest.parent().ok_or("manifest")?)?.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            let file = f.file_name().unwrap_or_default().to_string_lossy().to_string();
            let low = file.to_lowercase();
            if f.is_file() && ["licen", "copying", "notice", "unlicense"].iter().any(|w| low.starts_with(w)) && !low.ends_with(".html") {
                println!("\n--- {file}\n{}", String::from_utf8_lossy(&std::fs::read(&f)?).trim());
            }
        }
    }
    Ok(())
}

fn part(kind: &str, name: &str, version: &str, licences: Vec<String>, purl: String, source: Option<String>) -> Value {
    let licences: BTreeSet<String> = licences.into_iter().collect();
    let mut p = json!({"type": kind, "name": name, "version": version, "purl": purl, "bom-ref": purl,
        "licenses": licences.iter().map(|l| json!({"license": {"name": l}})).collect::<Vec<_>>()});
    if let Some(url) = source {
        p["externalReferences"] = json!([{"type": "source-distribution", "url": url}]);
    }
    p
}

fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn ubuntu(root: &Path) -> Res<Vec<Value>> {
    let form = "${Package}\t${Version}\t${Architecture}\t${source:Package}\t${source:Version}\n";
    let out = Command::new("dpkg-query").arg(format!("--admindir={}/var/lib/dpkg", root.display())).args(["-W", "-f", form]).output()?;
    let mut parts = vec![];
    for line in String::from_utf8(out.stdout)?.lines() {
        let [name, version, arch, source, source_version] = line.split('\t').collect::<Vec<_>>()[..] else { return Err(line.into()) };
        let file = std::fs::read(root.join("usr/share/doc").join(name).join("copyright")).unwrap_or_default();
        let mut licences: Vec<String> = String::from_utf8_lossy(&file).lines()
            .filter_map(|l| Some(l.strip_prefix("License:")?.trim().to_string())).filter(|l| !l.is_empty()).collect();
        if licences.is_empty() {
            licences.push(format!("see /usr/share/doc/{name}/copyright"));
        }
        parts.push(part("library", name, version, licences, format!("pkg:deb/ubuntu/{name}@{}?arch={arch}", escape(version)),
            Some(format!("https://launchpad.net/ubuntu/+source/{}/{}", escape(source), escape(source_version)))));
    }
    if parts.len() < 50 { Err("the list of Ubuntu packages is not complete".into()) } else { Ok(parts) }
}

fn npm(folder: &Path, parts: &mut Vec<Value>) -> Res<()> {
    for entry in read_dir(folder)?.flatten() {
        let path = entry.path();
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let up = |p: &Path| p.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let is_package = up(&path) == "node_modules" || (up(&path).starts_with('@') && path.parent().is_some_and(|p| up(p) == "node_modules"));
        if is_package && let Ok(raw) = std::fs::read(path.join("package.json")) {
            let p: Value = serde_json::from_slice(&raw)?;
            let (name, version) = (text(&p, "name"), text(&p, "version"));
            if !name.is_empty() && !version.is_empty() {
                let one = |l: &Value| l.as_str().or(l["type"].as_str()).unwrap_or("see package").to_string();
                let l = if p["license"].is_null() { &p["licenses"] } else { &p["license"] };
                let licences = l.as_array().map(|a| a.iter().map(one).collect()).unwrap_or_else(|| vec![one(l)]);
                parts.push(part("library", &name, &version, licences, format!("pkg:npm/{}@{version}", name.replace('@', "%40")), None));
            }
        }
        npm(&path, parts)?;
    }
    Ok(())
}

pub fn list(root: &str, name: &str, version: &str, cargo: &str) -> Res<()> {
    let root = Path::new(root);
    let mut parts = ubuntu(root)?;
    let kuma = root.join("opt/uptime-kuma");
    if kuma.exists() {
        let v = read_to_string(kuma.join("VERSION"))?.trim().to_string();
        let page = format!("https://github.com/louislam/uptime-kuma/tree/{v}");
        parts.push(part("application", "uptime-kuma", &v, vec!["MIT".into()], format!("pkg:github/louislam/uptime-kuma@{v}"), Some(page)));
        let out = Command::new(kuma.join("node/bin/node")).arg("--version").output()?;
        let v = String::from_utf8(out.stdout)?.trim().trim_start_matches('v').to_string();
        let page = format!("https://nodejs.org/dist/v{v}/node-v{v}.tar.gz");
        parts.push(part("application", "node", &v, vec!["MIT and others, see node/LICENSE".into()], format!("pkg:generic/node@{v}"), Some(page)));
        npm(&kuma, &mut parts)?;
    }
    for p in crates(cargo)? {
        let (name, version) = (text(&p, "name"), text(&p, "version"));
        let licence = p["license"].as_str().unwrap_or("see package").to_string();
        parts.push(part("library", &name, &version, vec![licence], format!("pkg:cargo/{name}@{version}"), None));
    }
    let unique: BTreeMap<String, Value> = parts.into_iter().map(|p| (text(&p, "purl"), p)).collect();
    let id = read_to_string("/proc/sys/kernel/random/uuid")?;
    println!("{:#}", json!({"bomFormat": "CycloneDX", "specVersion": "1.6", "serialNumber": format!("urn:uuid:{}", id.trim()), "version": 1,
        "metadata": {"component": {"type": "operating-system", "name": name, "version": version, "bom-ref": name}},
        "components": unique.into_values().collect::<Vec<_>>()}));
    Ok(())
}
