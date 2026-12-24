use anyhow::{bail, Result};
use chrono::{Local, NaiveDate};
use rusqlite::{params, types::Value as Sql, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

pub const CSF: &[&str] = &["Govern", "Identify", "Protect", "Detect", "Respond", "Recover"];

#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Text, Score, Date, Int(i64, i64), Choice(&'static [&'static str]) }

pub struct Field { pub key: &'static str, pub label: &'static str, pub kind: Kind, pub required: bool }
const fn f(key: &'static str, label: &'static str, kind: Kind) -> Field { Field { key, label, kind, required: false } }
const fn req(key: &'static str, label: &'static str, kind: Kind) -> Field { Field { key, label, kind, required: true } }

pub struct Entity { pub table: &'static str, pub sheet: &'static str, pub prefix: &'static str, pub fields: &'static [Field] }

use Kind::*;
pub const RISKS: Entity = Entity { table: "risks", sheet: "Risks", prefix: "R", fields: &[
    f("code", "Risk ID", Text),
    req("title", "Title", Text),
    f("description", "Description", Text),
    f("cause", "Cause", Text),
    f("consequence", "Consequence", Text),
    f("domain", "Domain", Choice(&["IT / Cyber", "OT / Production", "Safety / EHS", "Operations", "Compliance", "Finance", "Supply chain", "Other"])),
    f("csf", "NIST CSF Function", Choice(CSF)),
    f("area", "Area", Text),
    req("owner", "Owner (username)", Text),
    req("il", "Inherent Likelihood (1-5)", Score),
    req("ii", "Inherent Impact (1-5)", Score),
    req("rl", "Residual Likelihood (1-5)", Score),
    req("ri", "Residual Impact (1-5)", Score),
    req("treatment", "Treatment", Choice(&["Mitigate", "Accept", "Transfer", "Avoid"])),
    req("status", "Status", Choice(&["Open", "In treatment", "Monitoring", "Closed"])),
    f("identified", "Identified Date", Date),
    f("review", "Next Review Date", Date),
    f("closed", "Closed Date", Date),
    f("ticket", "Ticket Reference", Text),
]};
pub const ACTIONS: Entity = Entity { table: "actions", sheet: "Actions", prefix: "A", fields: &[
    f("code", "Action ID", Text),
    req("risk", "Risk ID", Text),
    req("title", "Action", Text),
    f("assignee", "Assignee (username)", Text),
    f("due", "Due Date", Date),
    f("progress", "Progress %", Int(0, 100)),
    req("status", "Status", Choice(&["Open", "In progress", "Done", "Cancelled"])),
    f("notes", "Notes", Text),
]};
pub const CONTROLS: Entity = Entity { table: "controls", sheet: "Controls", prefix: "C", fields: &[
    f("code", "Control ID", Text),
    req("risk", "Risk ID", Text),
    req("title", "Control", Text),
    f("kind", "Type", Choice(&["Preventive", "Detective", "Corrective"])),
    f("effectiveness", "Effectiveness", Choice(&["Effective", "Partially effective", "Ineffective", "Not tested"])),
    f("tested", "Last Tested Date", Date),
    f("evidence", "Evidence", Text),
]};

pub fn entity(name: &str) -> Option<&'static Entity> {
    [&RISKS, &ACTIONS, &CONTROLS].into_iter().find(|e| e.table == name)
}

pub fn now() -> String { Local::now().format("%Y-%m-%d %H:%M:%S").to_string() }
pub fn today() -> String { Local::now().format("%Y-%m-%d").to_string() }

pub fn open(path: &str) -> Result<Connection> {
    let c = Connection::open(path)?;
    c.busy_timeout(std::time::Duration::from_secs(10))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
    let mut ddl = String::from(
        "CREATE TABLE IF NOT EXISTS users(id INTEGER PRIMARY KEY, username TEXT NOT NULL UNIQUE COLLATE NOCASE,
           full_name TEXT NOT NULL DEFAULT '', role TEXT NOT NULL CHECK(role IN ('admin','owner','viewer','auditor')),
           hash TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1, must_change INTEGER NOT NULL DEFAULT 0,
           fails INTEGER NOT NULL DEFAULT 0, locked_until INTEGER NOT NULL DEFAULT 0) STRICT;
         CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, expires INTEGER NOT NULL) STRICT;
         CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
         CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY, ts TEXT NOT NULL, user TEXT NOT NULL, action TEXT NOT NULL, ref TEXT NOT NULL, detail TEXT NOT NULL) STRICT;
         CREATE TRIGGER IF NOT EXISTS audit_no_update BEFORE UPDATE ON audit BEGIN SELECT RAISE(ABORT,'audit log is append-only'); END;
         CREATE TRIGGER IF NOT EXISTS audit_no_delete BEFORE DELETE ON audit BEGIN SELECT RAISE(ABORT,'audit log is append-only'); END;");
    for e in [&RISKS, &ACTIONS, &CONTROLS] {
        let cols: Vec<String> = e.fields.iter().map(|f| match f.key {
            "code" => "code TEXT NOT NULL UNIQUE COLLATE NOCASE".into(),
            "risk" => "risk TEXT NOT NULL COLLATE NOCASE REFERENCES risks(code)".into(),
            k => match f.kind {
                Score => format!("{k} INTEGER NOT NULL CHECK({k} BETWEEN 1 AND 5)"),
                Int(..) => format!("{k} INTEGER NOT NULL DEFAULT 0"),
                _ => format!("{k} TEXT NOT NULL DEFAULT ''"),
            },
        }).collect();
        ddl += &format!("CREATE TABLE IF NOT EXISTS {}(id INTEGER PRIMARY KEY, {}, version INTEGER NOT NULL DEFAULT 1, updated TEXT NOT NULL) STRICT;", e.table, cols.join(", "));
    }
    c.execute_batch(&ddl)?;
    for (k, v) in [("site_name", "Local site"), ("medium_from", "5"), ("high_from", "10"), ("critical_from", "20")] {
        c.execute("INSERT OR IGNORE INTO settings VALUES(?1,?2)", params![k, v])?;
    }
    Ok(c)
}

pub fn audit(c: &Connection, user: &str, action: &str, r: &str, detail: &str) -> Result<()> {
    c.execute("INSERT INTO audit(ts,user,action,ref,detail) VALUES(?1,?2,?3,?4,?5)", params![now(), user, action, r, detail])?;
    Ok(())
}

pub fn rows(c: &Connection, sql: &str, p: &[Sql]) -> Result<Vec<Value>> {
    let mut st = c.prepare(sql)?;
    let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
    let out = st.query_map(rusqlite::params_from_iter(p.iter()), |r| {
        let mut m = Map::new();
        for (i, n) in names.iter().enumerate() {
            let v = match r.get::<_, Sql>(i)? { Sql::Integer(x) => json!(x), Sql::Real(x) => json!(x), Sql::Text(x) => json!(x), _ => Value::Null };
            m.insert(n.clone(), v);
        }
        Ok(Value::Object(m))
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(out)
}

pub fn find(c: &Connection, e: &Entity, code: &str) -> Result<Option<Value>> {
    Ok(rows(c, &format!("SELECT * FROM {} WHERE code=?1", e.table), &[Sql::Text(code.into())])?.pop())
}

fn next_code(c: &Connection, e: &Entity) -> Result<String> {
    let max: Option<i64> = c.query_row(
        &format!("SELECT MAX(CAST(substr(code,3) AS INTEGER)) FROM {} WHERE code LIKE '{}-%'", e.table, e.prefix), [], |r| r.get(0)).optional()?.flatten();
    Ok(format!("{}-{:04}", e.prefix, max.unwrap_or(0) + 1))
}

fn text_of(v: Option<&Value>) -> String {
    match v { Some(Value::String(s)) => s.trim().to_string(), Some(Value::Number(n)) => n.to_string(), _ => String::new() }
}

fn number(s: &str, lo: i64, hi: i64, label: &str) -> Result<i64> {
    match s.parse::<f64>() {
        Ok(x) if x.fract() == 0.0 && x >= lo as f64 && x <= hi as f64 => Ok(x as i64),
        _ => bail!("{label}: enter a whole number from {lo} to {hi}"),
    }
}

/// Validate and insert (code empty or unknown) or update one record. Returns its code.
pub fn save(c: &Connection, e: &Entity, input: &Value, user: &str) -> Result<String> {
    let mut code = text_of(input.get("code"));
    let old = if code.is_empty() { None } else { find(c, e, &code)? };
    if let Some(o) = &old {
        if let Some(v) = input.get("version").and_then(Value::as_i64) {
            if v != o["version"].as_i64().unwrap_or(0) { bail!("{code} was changed by someone else. Reload and try again."); }
        }
    }
    if code.is_empty() { code = next_code(c, e)?; }
    let mut names = vec![];
    let mut vals: Vec<Sql> = vec![];
    for fd in e.fields {
        if fd.key == "code" { continue; }
        // A key that is absent keeps the stored value
        let mut s = match input.get(fd.key) { Some(v) => text_of(Some(v)), None => text_of(old.as_ref().and_then(|o| o.get(fd.key))) };
        if fd.required && s.is_empty() { bail!("{} is required", fd.label); }
        if s.len() > 8000 { bail!("{} is too long", fd.label); }
        let v = match fd.kind {
            Score => Sql::Integer(number(&s, 1, 5, fd.label)?),
            Int(lo, hi) => Sql::Integer(if s.is_empty() { 0 } else { number(&s, lo, hi, fd.label)? }),
            Date => {
                if !s.is_empty() && NaiveDate::parse_from_str(&s, "%Y-%m-%d").is_err() { bail!("{}: use the format YYYY-MM-DD", fd.label); }
                Sql::Text(s)
            }
            Choice(opts) => {
                if !s.is_empty() {
                    match opts.iter().find(|o| o.eq_ignore_ascii_case(&s)) { Some(o) => s = o.to_string(), None => bail!("{}: '{s}' is not one of {}", fd.label, opts.join(", ")) }
                }
                Sql::Text(s)
            }
            Text => {
                if fd.key == "risk" {
                    let r = find(c, &RISKS, &s)?;
                    match r { Some(r) => s = text_of(r.get("code")), None => bail!("Risk ID {s} does not exist") }
                }
                Sql::Text(s)
            }
        };
        names.push(fd.key);
        vals.push(v);
    }
    if e.table == "risks" {
        let at = |k: &str| names.iter().position(|n| *n == k).unwrap();
        let closed = vals[at("status")] == Sql::Text("Closed".into());
        let ci = at("closed");
        if !closed { vals[ci] = Sql::Text(String::new()); } else if vals[ci] == Sql::Text(String::new()) { vals[ci] = Sql::Text(today()); }
        let ii = at("identified");
        if vals[ii] == Sql::Text(String::new()) { vals[ii] = Sql::Text(today()); }
    }
    let mut changes = vec![];
    if let Some(o) = &old {
        for (n, v) in names.iter().zip(&vals) {
            let new = match v { Sql::Integer(i) => i.to_string(), Sql::Text(t) => t.clone(), _ => String::new() };
            let was = text_of(o.get(*n));
            if was != new { changes.push(format!("{n}: '{was}' -> '{new}'")); }
        }
        if changes.is_empty() { return Ok(code); }
    }
    names.push("updated");
    vals.push(Sql::Text(now()));
    vals.push(Sql::Text(code.clone()));
    let n = vals.len();
    let sql = if old.is_some() {
        let set: Vec<String> = names.iter().enumerate().map(|(i, k)| format!("{k}=?{}", i + 1)).collect();
        format!("UPDATE {} SET {}, version=version+1 WHERE code=?{n}", e.table, set.join(","))
    } else {
        let ph: Vec<String> = (1..=n).map(|i| format!("?{i}")).collect();
        format!("INSERT INTO {}({},code) VALUES({})", e.table, names.join(","), ph.join(","))
    };
    c.execute(&sql, rusqlite::params_from_iter(vals.iter()))?;
    let detail = if old.is_some() { changes.join("; ") } else { text_of(input.get("title")) };
    audit(c, user, if old.is_some() { "update" } else { "create" }, &code, &detail)?;
    Ok(code)
}
