mod db;
mod excel;
mod update;

use anyhow::{bail, Context, Result};
use argon2::{password_hash::PasswordHash, Argon2, PasswordHasher, PasswordVerifier};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{header, HeaderMap, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, types::Value as Sql, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::{Arc, Mutex}};

type Db = Arc<Mutex<Connection>>;
/// The same words as on the ISO, the boot menu and the console.
const PRODUCT: &str = concat!("grc-dashboard ", env!("CARGO_PKG_VERSION"));
const SESSION_SECS: i64 = 8 * 3600;

struct Fail(StatusCode, String);
impl IntoResponse for Fail {
    fn into_response(self) -> Response { (self.0, Json(json!({ "error": self.1 }))).into_response() }
}
impl<E: Into<anyhow::Error>> From<E> for Fail {
    fn from(e: E) -> Self { Fail(StatusCode::BAD_REQUEST, e.into().to_string()) }
}
type Res<T> = std::result::Result<T, Fail>;
fn deny() -> Fail { Fail(StatusCode::FORBIDDEN, "Your role does not allow this".into()) }

#[derive(Clone)]
struct User { id: i64, name: String, full: String, role: String, must_change: bool }

fn epoch() -> i64 { chrono::Utc::now().timestamp() }

fn token_of(h: &HeaderMap) -> Option<String> {
    h.get(header::COOKIE)?.to_str().ok()?.split(';').find_map(|p| p.trim().strip_prefix("grc_session=").map(String::from))
}

/// The signed-in user. A pending password change blocks everything except that change.
fn auth_any(c: &Connection, h: &HeaderMap) -> Res<User> {
    let t = token_of(h).unwrap_or_default();
    c.query_row(
        "SELECT u.id,u.username,u.full_name,u.role,u.must_change FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.token=?1 AND s.expires>?2 AND u.active=1",
        params![t, epoch()],
        |r| Ok(User { id: r.get(0)?, name: r.get(1)?, full: r.get(2)?, role: r.get(3)?, must_change: r.get(4)? }),
    ).optional()?.ok_or(Fail(StatusCode::UNAUTHORIZED, "Please sign in".into()))
}
fn auth(c: &Connection, h: &HeaderMap) -> Res<User> {
    let u = auth_any(c, h)?;
    if u.must_change { return Err(Fail(StatusCode::FORBIDDEN, "Change your password first".into())); }
    Ok(u)
}
fn admin(c: &Connection, h: &HeaderMap) -> Res<User> {
    let u = auth(c, h)?;
    if u.role != "admin" { return Err(deny()); }
    Ok(u)
}

fn hash(pw: &str) -> Result<String> {
    if pw.chars().count() < 12 { bail!("Password must have at least 12 characters"); }
    Ok(Argon2::default().hash_password(pw.as_bytes()).map_err(|e| anyhow::anyhow!("{e}"))?.to_string())
}
fn verify(pw: &str, h: &str) -> bool {
    PasswordHash::new(h).map(|p| Argon2::default().verify_password(pw.as_bytes(), &p).is_ok()).unwrap_or(false)
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(Value::as_str).unwrap_or("").trim() }

async fn login(State(d): State<Db>, Json(b): Json<Value>) -> Res<Response> {
    let c = d.lock().unwrap();
    let bad = || Fail(StatusCode::UNAUTHORIZED, "Wrong user name or password, or the account is locked".into());
    let name = s(&b, "username").to_string();
    let row: Option<(i64, String, i64, i64)> = c.query_row(
        "SELECT id,hash,fails,locked_until FROM users WHERE username=?1 AND active=1", [&name],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
    let Some((id, h, fails, locked)) = row else { return Err(bad()) };
    if locked > epoch() { return Err(bad()); }
    if !verify(b.get("password").and_then(Value::as_str).unwrap_or(""), &h) {
        let n = fails + 1;
        let lock = if n >= 5 { epoch() + 900 } else { 0 };
        c.execute("UPDATE users SET fails=?1, locked_until=?2 WHERE id=?3", params![if n >= 5 { 0 } else { n }, lock, id])?;
        db::audit(&c, &name, "login-failed", "user", if lock > 0 { "account locked for 15 minutes" } else { "" })?;
        return Err(bad());
    }
    let mut raw = [0u8; 32];
    OsRng.fill_bytes(&mut raw);
    let token: String = raw.iter().map(|x| format!("{x:02x}")).collect();
    c.execute("DELETE FROM sessions WHERE expires<=?1", [epoch()])?;
    c.execute("INSERT INTO sessions VALUES(?1,?2,?3)", params![token, id, epoch() + SESSION_SECS])?;
    c.execute("UPDATE users SET fails=0, locked_until=0 WHERE id=?1", [id])?;
    db::audit(&c, &name, "login", "user", "")?;
    let secure = if std::env::var("GRC_INSECURE").is_ok() { "" } else { " Secure;" };
    let cookie = format!("grc_session={token}; HttpOnly;{secure} SameSite=Strict; Path=/; Max-Age={SESSION_SECS}");
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))).into_response())
}

async fn logout(State(d): State<Db>, h: HeaderMap) -> Res<Json<Value>> {
    if let Some(t) = token_of(&h) { d.lock().unwrap().execute("DELETE FROM sessions WHERE token=?1", [t])?; }
    Ok(Json(json!({ "ok": true })))
}

async fn password(State(d): State<Db>, h: HeaderMap, Json(b): Json<Value>) -> Res<Json<Value>> {
    let c = d.lock().unwrap();
    let u = auth_any(&c, &h)?;
    let old: String = c.query_row("SELECT hash FROM users WHERE id=?1", [u.id], |r| r.get(0))?;
    let new = b.get("new").and_then(Value::as_str).unwrap_or("");
    let current = b.get("current").and_then(Value::as_str).unwrap_or("");
    if !verify(current, &old) { return Err(anyhow::anyhow!("Current password is wrong").into()); }
    if new == current { return Err(anyhow::anyhow!("Choose a different password").into()); }
    c.execute("UPDATE users SET hash=?1, must_change=0 WHERE id=?2", params![hash(new)?, u.id])?;
    c.execute("DELETE FROM sessions WHERE user_id=?1 AND token<>?2", params![u.id, token_of(&h).unwrap_or_default()])?;
    db::audit(&c, &u.name, "password-change", "user", "")?;
    Ok(Json(json!({ "ok": true })))
}

fn meta() -> Value {
    let mut m = serde_json::Map::new();
    for e in [&db::RISKS, &db::ACTIONS, &db::CONTROLS] {
        m.insert(e.table.into(), e.fields.iter().map(|f| {
            let (t, o) = match f.kind {
                db::Kind::Text => ("text", json!(null)), db::Kind::Score => ("score", json!(null)), db::Kind::Date => ("date", json!(null)),
                db::Kind::Int(a, b) => ("int", json!([a, b])), db::Kind::Choice(o) => ("choice", json!(o)),
            };
            json!({ "key": f.key, "label": f.label, "type": t, "options": o, "required": f.required })
        }).collect());
    }
    Value::Object(m)
}

async fn data(State(d): State<Db>, h: HeaderMap) -> Res<Json<Value>> {
    let c = d.lock().unwrap();
    let u = auth_any(&c, &h)?;
    let me = json!({ "username": u.name, "full_name": u.full, "role": u.role, "must_change": u.must_change });
    if u.must_change { return Ok(Json(json!({ "me": me }))); }
    let settings: serde_json::Map<String, Value> = db::rows(&c, "SELECT * FROM settings", &[])?.iter().map(|r| (s(r, "key").to_string(), r["value"].clone())).collect();
    Ok(Json(json!({
        "me": me, "meta": meta(), "settings": settings, "today": db::today(),
        "risks": db::rows(&c, "SELECT * FROM risks ORDER BY code", &[])?,
        "actions": db::rows(&c, "SELECT * FROM actions ORDER BY code", &[])?,
        "controls": db::rows(&c, "SELECT * FROM controls ORDER BY code", &[])?,
        "people": db::rows(&c, "SELECT username, full_name FROM users WHERE active=1 ORDER BY username", &[])?,
        "sqlite": rusqlite::version(),
    })))
}

/// admin edits everything; a risk owner edits own risks with their actions and controls,
/// and may report progress on actions assigned to them
async fn save(State(d): State<Db>, h: HeaderMap, Path(kind): Path<String>, Json(mut b): Json<Value>) -> Res<Json<Value>> {
    let mut c = d.lock().unwrap();
    let u = auth(&c, &h)?;
    let e = db::entity(&kind).ok_or_else(deny)?;
    let tx = c.transaction()?;
    let code = s(&b, "code").to_string();
    let old = if code.is_empty() { None } else { db::find(&tx, e, &code)? };
    if !code.is_empty() && old.is_none() { return Err(anyhow::anyhow!("{code} does not exist. Leave the ID empty for a new record.").into()); }
    if old.is_some() && b.get("version").and_then(Value::as_i64).is_none() { return Err(anyhow::anyhow!("Missing record version").into()); }
    if u.role != "admin" {
        if u.role != "owner" { return Err(deny()); }
        let owns = |risk: &str| -> Res<bool> { Ok(db::find(&tx, &db::RISKS, risk)?.map(|r| s(&r, "owner").eq_ignore_ascii_case(&u.name)).unwrap_or(false)) };
        if e.table == "risks" {
            match &old {
                Some(o) if !s(o, "owner").eq_ignore_ascii_case(&u.name) => return Err(deny()),
                Some(o) => { b["owner"] = o["owner"].clone(); }
                None => { b["owner"] = json!(u.name); }
            }
        } else if let Some(o) = &old {
            if !owns(s(o, "risk"))? {
                if e.table != "actions" || !s(o, "assignee").eq_ignore_ascii_case(&u.name) { return Err(deny()); }
                let mut only = json!({ "code": code, "version": b["version"] });
                for k in ["progress", "status", "notes"] { if let Some(v) = b.get(k) { only[k] = v.clone(); } }
                b = only;
            } else if b.get("risk").is_some() && !owns(s(&b, "risk"))? { return Err(deny()); }
        } else if !owns(s(&b, "risk"))? { return Err(deny()); }
    }
    let saved = db::save(&tx, e, &b, &u.name)?;
    tx.commit()?;
    Ok(Json(json!({ "code": saved })))
}

async fn users(State(d): State<Db>, h: HeaderMap) -> Res<Json<Value>> {
    let c = d.lock().unwrap();
    admin(&c, &h)?;
    Ok(Json(json!(db::rows(&c, "SELECT username, full_name, role, active, must_change FROM users ORDER BY username", &[])?)))
}

async fn save_user(State(d): State<Db>, h: HeaderMap, Json(b): Json<Value>) -> Res<Json<Value>> {
    let c = d.lock().unwrap();
    let me = admin(&c, &h)?;
    let name = s(&b, "username").to_lowercase();
    let role = s(&b, "role");
    if name.is_empty() || name.len() > 40 || !name.chars().all(|x| x.is_ascii_alphanumeric() || "._-".contains(x)) {
        return Err(anyhow::anyhow!("User name: letters, digits, dot, dash or underscore").into());
    }
    if !["admin", "owner", "viewer", "auditor"].contains(&role) { return Err(anyhow::anyhow!("Unknown role").into()); }
    let active = b.get("active").and_then(Value::as_bool).unwrap_or(true);
    let pw = b.get("password").and_then(Value::as_str).unwrap_or("");
    let id: Option<i64> = c.query_row("SELECT id FROM users WHERE username=?1", [&name], |r| r.get(0)).optional()?;
    if id == Some(me.id) && (!active || role != "admin") { return Err(anyhow::anyhow!("You cannot remove your own admin access").into()); }
    if id == Some(me.id) && !pw.is_empty() { return Err(anyhow::anyhow!("Use 'Change password' for your own account").into()); }
    match id {
        Some(id) => {
            c.execute("UPDATE users SET full_name=?1, role=?2, active=?3 WHERE id=?4", params![s(&b, "full_name"), role, active, id])?;
            if !pw.is_empty() {
                c.execute("UPDATE users SET hash=?1, must_change=1, fails=0, locked_until=0 WHERE id=?2", params![hash(pw)?, id])?;
            }
            if !pw.is_empty() || !active { c.execute("DELETE FROM sessions WHERE user_id=?1", [id])?; }
        }
        None => {
            c.execute("INSERT INTO users(username,full_name,role,hash,active,must_change) VALUES(?1,?2,?3,?4,?5,1)",
                params![name, s(&b, "full_name"), role, hash(pw)?, active])?;
        }
    }
    db::audit(&c, &me.name, "user-save", &name, &format!("role {role}, active {active}{}", if pw.is_empty() { "" } else { ", password set" }))?;
    Ok(Json(json!({ "ok": true })))
}

async fn save_settings(State(d): State<Db>, h: HeaderMap, Json(b): Json<Value>) -> Res<Json<Value>> {
    let c = d.lock().unwrap();
    let me = admin(&c, &h)?;
    let n = |k: &str| s(&b, k).parse::<i64>().unwrap_or(0);
    let (m, hi, cr) = (n("medium_from"), n("high_from"), n("critical_from"));
    if !(1 < m && m < hi && hi < cr && cr <= 25) { return Err(anyhow::anyhow!("Thresholds must increase: 1 < medium < high < critical <= 25").into()); }
    for k in ["site_name", "medium_from", "high_from", "critical_from"] {
        c.execute("UPDATE settings SET value=?1 WHERE key=?2", params![s(&b, k), k])?;
    }
    db::audit(&c, &me.name, "settings", "settings", &b.to_string())?;
    Ok(Json(json!({ "ok": true })))
}

async fn audit_log(State(d): State<Db>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Res<Json<Value>> {
    let c = d.lock().unwrap();
    let u = auth(&c, &h)?;
    if u.role != "admin" && u.role != "auditor" { return Err(deny()); }
    let like = format!("%{}%", q.get("q").map(String::as_str).unwrap_or(""));
    Ok(Json(json!(db::rows(&c, "SELECT ts,user,action,ref,detail FROM audit WHERE ref LIKE ?1 OR user LIKE ?1 OR action LIKE ?1 ORDER BY id DESC LIMIT 500", &[Sql::Text(like)])?)))
}

fn xlsx(name: &str, bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_string()),
      (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], bytes).into_response()
}
async fn export(State(d): State<Db>, h: HeaderMap) -> Res<Response> {
    let c = d.lock().unwrap();
    let u = auth(&c, &h)?;
    db::audit(&c, &u.name, "export", "excel", "")?;
    Ok(xlsx(&format!("GRC-Risk-Register-{}.xlsx", db::today()), excel::workbook(Some(&c))?))
}
async fn template(State(d): State<Db>, h: HeaderMap) -> Res<Response> {
    auth(&d.lock().unwrap(), &h)?;
    Ok(xlsx("GRC-Risk-Template.xlsx", excel::workbook(None)?))
}
async fn import(State(d): State<Db>, h: HeaderMap, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Res<Json<excel::Report>> {
    let mut c = d.lock().unwrap();
    let u = admin(&c, &h)?;
    Ok(Json(excel::import(&mut c, body.to_vec(), q.get("apply").map(String::as_str) == Some("1"), &u.name)?))
}

/// CSRF defence (with SameSite=Strict) and security headers
async fn guard(req: Request, next: Next) -> Response {
    if req.method() != Method::GET && req.method() != Method::HEAD && !req.headers().contains_key("x-grc") {
        return Fail(StatusCode::FORBIDDEN, "Missing request header".into()).into_response();
    }
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    for (k, v) in [
        ("content-security-policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; script-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"),
        ("x-content-type-options", "nosniff"), ("x-frame-options", "DENY"), ("referrer-policy", "no-referrer"), ("cache-control", "no-store"),
    ] {
        h.insert(k, v.parse().unwrap());
    }
    r
}

fn page() -> String { include_str!("../static/index.html").replace("{{product}}", PRODUCT) }

fn app(d: Db) -> Router {
    let file = |t: &'static str, body: &'static str| get(move || async move { ([(header::CONTENT_TYPE, t)], body) });
    Router::new()
        .route("/", get(|| async { ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page()) }))
        .route("/app.js", file("text/javascript; charset=utf-8", include_str!("../static/app.js")))
        .route("/app.css", file("text/css; charset=utf-8", include_str!("../static/app.css")))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/password", post(password))
        .route("/api/data", get(data))
        .route("/api/save/{kind}", post(save))
        .route("/api/users", get(users).post(save_user))
        .route("/api/settings", post(save_settings))
        .route("/api/audit", get(audit_log))
        .route("/api/export.xlsx", get(export))
        .route("/api/template.xlsx", get(template))
        .route("/api/import", post(import))
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024))
        .layer(middleware::from_fn(guard))
        .with_state(d)
}

fn backup(c: &Connection, dir: &str, keep: usize) -> Result<String> {
    std::fs::create_dir_all(dir)?;
    let out = format!("{dir}/grc-{}.db", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    c.execute("VACUUM INTO ?1", [&out])?;
    let mut old: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).map(|n| n.starts_with("grc-") && n.ends_with(".db")).unwrap_or(false)).collect();
    old.sort();
    while old.len() > keep { std::fs::remove_file(old.remove(0))?; }
    Ok(out)
}

#[tokio::main]
async fn main() -> Result<()> {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = env("GRC_DB", "/var/lib/grc/grc.db");
    let arg = |i: usize| args.get(i).map(String::as_str).context("missing argument");
    match args.first().map(String::as_str).unwrap_or("serve") {
        "set-admin" => {
            // password is read from stdin so it never appears in the process list
            let c = db::open(&path)?;
            let name = arg(1)?.to_lowercase();
            let mut pw = String::new();
            std::io::stdin().read_line(&mut pw)?;
            let h = hash(pw.trim_end_matches(['\r', '\n']))?;
            c.execute("INSERT INTO users(username,full_name,role,hash) VALUES(?1,'Administrator','admin',?2)
                       ON CONFLICT(username) DO UPDATE SET hash=?2, role='admin', active=1, fails=0, locked_until=0", params![name, h])?;
            c.execute("DELETE FROM sessions WHERE user_id=(SELECT id FROM users WHERE username=?1)", [&name])?;
            db::audit(&c, "console", "set-admin", &name, "")?;
        }
        "backup" => println!("{}", backup(&db::open(&path)?, arg(1)?, 30)?),
        "template" => std::fs::write(arg(1)?, excel::workbook(None)?)?,
        "update" => update::run()?,
        "version" => println!("{PRODUCT} (SQLite {})", rusqlite::version()),
        "serve" => {
            let router = app(Arc::new(Mutex::new(db::open(&path)?)));
            let listen: std::net::SocketAddr = env("GRC_LISTEN", "127.0.0.1:8080").parse()?;
            match (std::env::var("GRC_CERT"), std::env::var("GRC_KEY")) {
                (Ok(cert), Ok(key)) => {
                    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
                    if let Ok(plain) = env("GRC_REDIRECT", "").parse::<std::net::SocketAddr>() {
                        let to_https = Router::new().fallback(|h: HeaderMap| async move {
                            let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").split(':').next().unwrap_or("").to_string();
                            Redirect::permanent(&format!("https://{host}/"))
                        });
                        tokio::spawn(async move { let _ = axum_server::bind(plain).serve(to_https.into_make_service()).await; });
                    }
                    axum_server::bind_rustls(listen, tls).serve(router.into_make_service()).await?;
                }
                _ => axum_server::bind(listen).serve(router.into_make_service()).await?,
            }
        }
        other => bail!("unknown command {other}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_page_names_product_and_version() {
        assert!(super::page().contains(concat!("<footer>grc-dashboard ", env!("CARGO_PKG_VERSION"), "</footer>")));
    }
}
