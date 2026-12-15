//! `cops steward [-s SID] up [--dry-run] [--no-brain] [--port N]` (Python `commands/steward.py` `cmd_up`): `on` (= `steward_cmd_toggle`) +
//! `close`in bıraktığı `# CLOSED` `models.tsv` satırlarını (kayıtlı her proje için) geri aç (`close.uncomment_models`, `roster.lock` altında,
//! atomik yazım + `tsv_rows` gölgesi) + beyni başlat (`POST /api/steward/brain {"action":"start"}`, `json.dumps` düz çıktı).
//!
//! Çıktı sona kadar BİRİKTİRİLİR; Python'a devir (`None`/`Err`) herhangi bir yazımdan ÖNCE kararlaştırılır: önkoşullar (ayar/proje belgesi
//! okunur, `models.tsv` UTF-8 ve Python `splitlines`ın ek ayraçlarını içermiyor, ilk proxy/token denetimi) `on`dan önce sınanır.
//! Tek artakalan: `on` yazıldıktan sonra beyin isteği HİÇ gitmezse (http_proxy ortamı gibi) devir `on`u yineler (idempotent; denetim olayı iki).

use crate::steward_cmd_b::{load_projects_of, valid_name};
use crate::steward_cmd_panelcli as pc;
use crate::steward_cmd_toggle as toggle;
use cops_state::fsutil::FileLock;
use cops_state::roster::read_text;
use cops_state::{Json, Map, StateDir, StateDocs};
use cops_steward_core::pyc;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct UpArgs {
    pub dry_run: bool,
    pub no_brain: bool,
    pub port: u16,
}

/// `args`: `up` SONRASI. `None` = Python'a (`=` biçimi, kısaltma, yinelenen seçenek, konumsal).
pub fn parse(args: &[&str]) -> Option<UpArgs> {
    let (v, f, _) = pc::scan(args, &["--port"], &[], &["--dry-run", "--no-brain"], 0)?;
    Some(UpArgs {
        dry_run: f.iter().any(|x| x == "--dry-run"),
        no_brain: f.iter().any(|x| x == "--no-brain"),
        port: match pc::val(&v, &["--port"]) {
            Some(p) => pc::port_of(&p)?,
            None => pc::DEFAULT_PORT,
        },
    })
}

/// Python `close._first_field`.
fn first_field(line: &str) -> String {
    let s = cops_state::pycompat::strip(line);
    if s.is_empty() {
        return String::new();
    }
    let f = if s.contains('\t') {
        s.split('\t').next().unwrap_or("")
    } else {
        s.split(cops_state::pycompat::is_space)
            .find(|x| !x.is_empty())
            .unwrap_or("")
    };
    cops_state::pycompat::strip(f).to_string()
}

/// `str.splitlines()`in Rust'ın `lines()`ından ayrıldığı karakterler (`\n` hariç: ona gerek yok, `\r` evrensel satır sonuyla zaten `\n`).
fn exotic_break(t: &str) -> bool {
    t.chars().any(|c| {
        matches!(
            c,
            '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        )
    })
}

#[derive(PartialEq, Debug)]
enum St {
    NotFound,
    Active,
    Restored,
}

/// `close.uncomment_models` dönüştürücüsü: (durum, yeni satırlar | None). Python gibi: yalnız İLK CLOSED eşleşmesi açılır.
fn transform(lines: &[String], base: &str, dry_run: bool) -> (St, Option<Vec<String>>) {
    let mut status = St::NotFound;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let stripped = pyc::lstrip(line);
        let mut cur = line.clone();
        if let Some(rest) = stripped.strip_prefix('#') {
            if status != St::Restored
                && pyc::rstrip(stripped).ends_with("# CLOSED")
                && first_field(rest) == base
            {
                status = St::Restored;
                if !dry_run {
                    let body = pyc::rstrip(rest);
                    let body = &body[..body.len() - "# CLOSED".len()];
                    cur = body.trim_end_matches(['\t', ' ']).to_string();
                }
            }
        } else if first_field(line) == base && status == St::NotFound {
            status = St::Active;
        }
        out.push(cur);
    }
    let write = status == St::Restored && !dry_run;
    (status, write.then_some(out))
}

/// `Err` = Python'a devir (kilit/okuma/yazma sorunu); `Ok(true)` = geri açıldı.
fn uncomment(docs: &StateDocs, base: &str, dry_run: bool) -> Result<bool, &'static str> {
    let path = docs.dir().models_tsv();
    let _lock = FileLock::roster(&path).map_err(|_| "roster.lock alınamadı")?;
    let text = match read_text(&path) {
        Ok(Some(t)) => t,
        Ok(None) => return Ok(false), // OSError -> "notfound"
        Err(_) => return Err("models.tsv okunamadı"),
    };
    if exotic_break(&text) {
        return Err("models.tsv Python splitlines ek ayracı içeriyor");
    }
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let (st, out) = transform(&lines, base, dry_run);
    if let Some(out) = out {
        let body = format!("{}\n", out.join("\n"));
        cops_state::fsutil::atomic_write_text(&path, &body, None)
            .map_err(|_| "models.tsv yazılamadı")?;
        docs.shadow_tsv(&path, true);
    }
    Ok(st == St::Restored)
}

/// `None`/`Err` = Python'a.
pub fn run(
    claudeops_dir: &str,
    sid: &str,
    a: &UpArgs,
    now: f64,
    token_file: &Path,
    token_display: &str,
) -> Result<(String, i32), &'static str> {
    let ro = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    let mut names: Vec<String> = load_projects_of(&ro, sid)
        .ok_or("proje belgesi okunamadı")?
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| valid_name(n))
        .collect();
    names.sort();
    // önkoşul: models.tsv Rust'ın Python ile aynı satırlayacağı bir dosya (yazımdan ÖNCE)
    match read_text(&StateDir::at(claudeops_dir).models_tsv()) {
        Ok(Some(t)) if exotic_break(&t) => return Err("models.tsv Python splitlines ek ayracı"),
        Ok(_) => {}
        Err(_) => return Err("models.tsv okunamadı"),
    }
    let (mut out, rc) = toggle::run(claudeops_dir, sid, true, now).ok_or("on yazılamadı")?;
    if rc != 0 {
        return Ok((out, rc));
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    for n in &names {
        if uncomment(&docs, n, a.dry_run)? {
            out.push_str(&format!(
                "  models.tsv: {n} geri açıldı{}\n",
                if a.dry_run {
                    " (kuru çalıştırma)"
                } else {
                    ""
                }
            ));
        }
    }
    if a.dry_run || a.no_brain {
        return Ok((out, 0));
    }
    let mut body = Map::new();
    body.insert("action".into(), Json::from("start"));
    let res = pc::post(
        a.port,
        "/api/steward/brain",
        body,
        sid,
        token_file,
        token_display,
    )?;
    let ok = res.get("ok").is_some_and(Json::truthy);
    out.push_str(&format!("{}\n", res.to_compact()));
    Ok((out, i32::from(!ok)))
}
