use crate::db::{self, Entity, Kind, ACTIONS, CONTROLS, RISKS};
use anyhow::{bail, Result};
use calamine::{Data, Reader, Xlsx};
use rusqlite::Connection;
use rust_xlsxwriter::*;
use serde_json::{Map, Value};
use std::io::Cursor;

const ENTITIES: [&Entity; 3] = [&RISKS, &ACTIONS, &CONTROLS];

/// Workbook with the current data; with `c == None` an empty template
pub fn workbook(c: Option<&Connection>) -> Result<Vec<u8>> {
    let mut wb = Workbook::new();
    let head = Format::new().set_bold().set_background_color(Color::RGB(0x1F2933)).set_font_color(Color::White).set_text_wrap().set_align(FormatAlign::VerticalCenter);
    let must = head.clone().set_background_color(Color::RGB(0x8A5A00));
    for e in ENTITIES {
        let data = match c { Some(c) => db::rows(c, &format!("SELECT * FROM {} ORDER BY code", e.table), &[])?, None => vec![] };
        let ws = wb.add_worksheet().set_name(e.sheet)?;
        ws.set_freeze_panes(1, 1)?;
        ws.set_row_height(0, 32)?;
        let last_row = (data.len() as u32 + 500).max(1000);
        for (i, fd) in e.fields.iter().enumerate() {
            let col = i as u16;
            ws.write_string_with_format(0, col, fd.label, if fd.required { &must } else { &head })?;
            ws.set_column_width(col, match fd.key { "description" | "cause" | "consequence" | "title" | "notes" | "evidence" => 40, _ => 18 })?;
            match fd.kind {
                Kind::Choice(opts) => { ws.add_data_validation(1, col, last_row, col, &DataValidation::new().allow_list_strings(opts)?)?; }
                Kind::Score => { ws.add_data_validation(1, col, last_row, col, &DataValidation::new().allow_whole_number(DataValidationRule::Between(1, 5)))?; }
                Kind::Int(lo, hi) => { ws.add_data_validation(1, col, last_row, col, &DataValidation::new().allow_whole_number(DataValidationRule::Between(lo as i32, hi as i32)))?; }
                _ => {}
            }
        }
        for (r, row) in data.iter().enumerate() {
            for (i, fd) in e.fields.iter().enumerate() {
                match &row[fd.key] {
                    Value::Number(n) => { ws.write_number(r as u32 + 1, i as u16, n.as_f64().unwrap_or(0.0))?; }
                    Value::String(s) if !s.is_empty() => { ws.write_string(r as u32 + 1, i as u16, s)?; }
                    _ => {}
                }
            }
        }
        ws.autofilter(0, 0, data.len().max(1) as u32, e.fields.len() as u16 - 1)?;
    }
    let ws = wb.add_worksheet().set_name("Guide")?;
    ws.set_column_width(0, 24)?;
    ws.set_column_width(1, 90)?;
    let guide = [
        ("How to use", "Fill in Risks first, then Actions and Controls. Import in the web app (admin)."),
        ("Orange headers", "Required columns. Do not rename or remove any header."),
        ("IDs", "Use R-0001, A-0001, C-0001. A row with an existing ID updates that record; a new ID adds one."),
        ("Actions / Controls", "Risk ID must match a risk in the Risks sheet or already in the system."),
        ("Dates", "Excel dates or text YYYY-MM-DD."),
        ("Score", "Likelihood x Impact. Low 1-4, Medium 5-9, High 10-19, Critical 20-25 (default, configurable)."),
        ("Likelihood 1-5", "1 Rare, 2 Unlikely, 3 Possible, 4 Likely, 5 Almost certain"),
        ("Impact 1-5", "1 Minor, 2 Limited, 3 Moderate, 4 Major, 5 Severe"),
        ("Note", "This is a general template, not an official corporate form. Confirm scales with your risk policy."),
    ];
    for (r, (a, b)) in guide.iter().enumerate() {
        ws.write_string_with_format(r as u32, 0, *a, &Format::new().set_bold().set_align(FormatAlign::Top))?;
        ws.write_string_with_format(r as u32, 1, *b, &Format::new().set_text_wrap())?;
    }
    Ok(wb.save_to_buffer()?)
}

fn cell(d: &Data) -> String {
    match d {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Float(f) if f.fract() == 0.0 => format!("{}", *f as i64),
        Data::DateTime(dt) => {
            // Excel serial date: day 25569 is 1970-01-01
            let days = dt.as_f64().floor() as i64 - 25569;
            chrono::DateTime::from_timestamp(days * 86400, 0).map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default()
        }
        other => other.to_string(),
    }
}

#[derive(serde::Serialize, Default)]
pub struct Report { pub created: usize, pub updated: usize, pub unchanged: usize, pub errors: Vec<String>, pub applied: bool }

/// All-or-nothing: any error, or `apply == false`, rolls everything back
pub fn import(c: &mut Connection, bytes: Vec<u8>, apply: bool, user: &str) -> Result<Report> {
    let mut wb: Xlsx<_> = match Xlsx::new(Cursor::new(bytes)) { Ok(w) => w, Err(_) => bail!("The file is not a readable .xlsx workbook") };
    let tx = c.transaction()?;
    let mut rep = Report::default();
    let mut found = false;
    for e in ENTITIES {
        if !wb.sheet_names().iter().any(|n| n == e.sheet) { continue; }
        found = true;
        let range = wb.worksheet_range(e.sheet)?;
        let mut it = range.rows();
        let Some(header) = it.next() else { continue };
        let header: Vec<String> = header.iter().map(cell).collect();
        let cols: Vec<Option<usize>> = e.fields.iter().map(|f| header.iter().position(|h| h.eq_ignore_ascii_case(f.label))).collect();
        let missing: Vec<&str> = e.fields.iter().zip(&cols).filter(|(f, c)| f.required && c.is_none()).map(|(f, _)| f.label).collect();
        if !missing.is_empty() { rep.errors.push(format!("{}: missing column(s) {}", e.sheet, missing.join(", "))); continue; }
        let mut seen = std::collections::HashSet::new();
        for (n, row) in it.enumerate() {
            let mut m = Map::new();
            for (f, col) in e.fields.iter().zip(&cols) {
                if let Some(i) = col { m.insert(f.key.into(), Value::String(row.get(*i).map(cell).unwrap_or_default())); }
            }
            if m.values().all(|v| v.as_str() == Some("")) { continue; }
            let code = m.get("code").and_then(Value::as_str).unwrap_or("").to_uppercase();
            if !code.is_empty() && !seen.insert(code.clone()) { rep.errors.push(format!("{} row {}: duplicate ID {code}", e.sheet, n + 2)); continue; }
            m.insert("code".into(), Value::String(code.clone()));
            let before = if code.is_empty() { None } else { db::find(&tx, e, &code)? };
            match db::save(&tx, e, &Value::Object(m), user) {
                Ok(saved) => match before {
                    None => rep.created += 1,
                    Some(b) if db::find(&tx, e, &saved)?.map(|a| a["version"] != b["version"]).unwrap_or(false) => rep.updated += 1,
                    Some(_) => rep.unchanged += 1,
                },
                Err(err) => rep.errors.push(format!("{} row {}: {err}", e.sheet, n + 2)),
            }
        }
    }
    if !found { bail!("No sheet named Risks, Actions or Controls was found. Start from the template."); }
    if apply && rep.errors.is_empty() {
        db::audit(&tx, user, "import", "excel", &format!("created {}, updated {}", rep.created, rep.updated))?;
        tx.commit()?;
        rep.applied = true;
    }
    Ok(rep)
}
