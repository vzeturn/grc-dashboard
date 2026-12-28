//! Chrome, driven over WebDriver, and plain requests with curl.
use crate::Res;
use crate::vm::until;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Child, Command, Stdio};

/// Status and body of a request. The certificate of a fresh machine is its own, so it is not checked here.
pub fn request(args: &[&str], body: Option<&Value>) -> Res<(u16, String)> {
    let mut c = Command::new("curl");
    c.args(["-sk", "-m", "60", "-w", "\n%{http_code}"]).args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
    if body.is_some() {
        c.args(["-H", "Content-Type: application/json", "--data-binary", "@-"]);
    }
    let mut child = c.spawn()?;
    let mut input = child.stdin.take().ok_or("curl")?;
    input.write_all(body.map(Value::to_string).unwrap_or_default().as_bytes())?;
    drop(input);
    let text = String::from_utf8(child.wait_with_output()?.stdout)?;
    let (body, status) = text.rsplit_once('\n').ok_or("curl")?;
    Ok((status.parse()?, body.to_string()))
}

pub struct Browser {
    driver: Child,
    session: String,
    folder: String,
}

impl Browser {
    pub fn start(folder: &str) -> Res<Self> {
        let path = std::env::var("CHROMEWEBDRIVER").map(|d| d + "/chromedriver").unwrap_or("chromedriver".into());
        let driver = Command::new(path).arg("--port=9515").stdout(Stdio::null()).spawn()?;
        let mut me = Self { driver, session: String::new(), folder: folder.into() };
        until("the browser is ready", 30, || Ok(request(&["http://127.0.0.1:9515/status"], None)?.0 == 200))?;
        let options = json!({"args": ["--headless=new", "--no-sandbox", "--window-size=1440,900"]});
        let caps = json!({"capabilities": {"alwaysMatch": {"acceptInsecureCerts": true, "goog:chromeOptions": options}}});
        let answer = me.call("", &caps)?;
        me.session = format!("/{}", answer["sessionId"].as_str().ok_or("no browser session")?);
        Ok(me)
    }

    fn call(&self, path: &str, body: &Value) -> Res<Value> {
        let (status, text) = request(&[&format!("http://127.0.0.1:9515/session{}{path}", self.session)], Some(body))?;
        let mut v: Value = serde_json::from_str(&text)?;
        if status == 200 { Ok(v["value"].take()) } else { Err(text.into()) }
    }

    pub fn go(&self, url: &str) -> Res<()> {
        self.call("/url", &json!({"url": url})).map(drop)
    }

    /// Waits until the page shows this text.
    pub fn sees(&self, text: &str) -> Res<()> {
        let script = json!({"script": "return document.body.innerText.includes(arguments[0])", "args": [text]});
        until(&format!("the page shows {text:?}"), 60, || Ok(self.call("/execute/sync", &script)? == json!(true)))
    }

    fn element(&self, css: &str) -> Res<String> {
        let v = self.call("/element", &json!({"using": "css selector", "value": css}))?;
        let id = v.as_object().and_then(|o| o.values().next()).and_then(Value::as_str).ok_or("no element")?;
        Ok(format!("/element/{id}"))
    }

    pub fn click(&self, css: &str) -> Res<()> {
        until(&format!("clicked {css}"), 30, || self.call(&format!("{}/click", self.element(css)?), &json!({})).map(|_| true))
    }

    pub fn fill(&self, css: &str, text: &str) -> Res<()> {
        self.call(&format!("{}/value", self.element(css)?), &json!({"text": text})).map(drop)
    }

    pub fn picture(&self, name: &str) -> Res<()> {
        let (_, text) = request(&[&format!("http://127.0.0.1:9515/session{}/screenshot", self.session)], None)?;
        let v: Value = serde_json::from_str(&text)?;
        let mut c = Command::new("base64").arg("-d").stdin(Stdio::piped()).stdout(std::fs::File::create(format!("{}/{name}.png", self.folder))?).spawn()?;
        c.stdin.take().ok_or("base64")?.write_all(v["value"].as_str().ok_or("no picture")?.as_bytes())?;
        c.wait()?;
        println!("ok  page: {name}");
        Ok(())
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = Command::new("curl").args(["-s", "-X", "DELETE", &format!("http://127.0.0.1:9515/session{}", self.session)]).output();
        let _ = self.driver.kill();
        let _ = self.driver.wait();
    }
}
