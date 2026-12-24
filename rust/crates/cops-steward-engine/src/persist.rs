//! C8d dilim 41 (G3): sahip cevabının kalıcılığı. Python `web_steward.py`: `_persist_owner_answer` (cevap projenin TOBEDECIDED.md'sine,
//! eylem taşıyorsa TODO.md'ye: yerel dosya + yalnız o dosya için git add/commit, uzak proje `tododoc::remote_edit_doc`), `_persist_if_due`
//! (tek kapı), `_persist_retryable`, `_persist_queue` (`state.persist_retry`), `_persist_failed_notify`, `_persist_retry_step(_inner)`
//! (kuyruğun en eski vadesi gelmiş maddesini bir kez dener) ve `http_answer`ın `persist_only` kolu.
//!
//! TASARIM: karar çekirdekte (`inserts::{tbd_insert_answer, todo_insert_answer, answer_has_action}`, `watchdecide::directive_is_nudge`);
//! burası yalnız G/Ç. Dış dünya portlarla: git [`GitPort`] (gerçek: [`GitCli`], testte sahte kayıt), uzak host [`RemoteIo`], ntfy/diag
//! kapanışları [`PersistPorts`]. Durum yazımı `StoreWriter` (`.lock` altında oku-değiştir-yaz; `_persist_queue` ile aynı: kayıt yokken
//! silme dosyaya DOKUNMAZ). Beyin tarafı, `python_gate` ve kimlik başına bellek kilidi (`ctx.lock`) ÇAĞIRANDA kalır; `PersistCtx::now`
//! tek saat: Python'daki `time.time()` ve `now` parametresi aynı değerdir. Canlı tick (`tickloop`) [`persist_retry_step`]i
//! `RealEffects` üstünden tick başında bir kez koşar; kalanı hâlâ bağsız.
//!
//! Bilinçli farklar: Python'un `repr(e)` hata metni (`answer_persist_failed.error`) Rust'ta hata metnidir (aynı olay adı + soru kimliği);
//! `git` süreçleri Python'daki gibi 20/30 sn zaman aşımlı, aşımda çocuk kendi başlattığımız olduğundan sonlandırılır; Python'un metin
//! kipi okuması (evrensel satır sonu, `errors="surrogateescape"`) `todofs::{read_doc, write_doc}`te taklit edilir.
use crate::remotesess::RemoteIo;
use crate::storewrite::StoreWriter;
use crate::tododoc::{remote_edit_doc, DocEnv};
use crate::todofs::{doc_write_path, read_doc, write_doc};
use cops_state::Json;
use cops_steward_core::inserts::{answer_has_action, tbd_insert_answer, todo_insert_answer};
use cops_steward_core::pyc;
use cops_steward_core::types::{Config, Question};
use cops_steward_core::watchdecide::directive_is_nudge;
use serde_json::{json, Map, Value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// py `PERSIST_NOTIFY_SECONDS`: geçici uzak hata bu kadar sürerse sahibe (bir kez) bildirilir.
pub const PERSIST_NOTIFY_SECONDS: f64 = 1800.0;
/// py `PERSIST_GIVE_UP_SECONDS`: bu kadar sonra yeniden deneme bırakılır (son bildirim).
pub const PERSIST_GIVE_UP_SECONDS: f64 = 86400.0;
/// py `REMOTE_BACKOFF_SECONDS`.
pub const REMOTE_BACKOFF_SECONDS: f64 = 600.0;
/// py `_PERSIST_TRANSIENT`.
pub const PERSIST_TRANSIENT: [&str; 5] = [
    "remote_unreadable",
    "remote_denied",
    "remote_conflict",
    "remote_write_failed",
    "no_folder",
];
/// py `_persist_if_due`: kalıcılık yazılabilen cevaplayanlar.
pub const PERSIST_ANSWERERS: [&str; 5] =
    ["owner_phone", "owner_panel", "owner_cli", "cops", "brain"];

/// `{"tbd": ..., "todo": ..., "retry": "queued"?}`: sıra korunur.
pub type Persisted = indexmap::IndexMap<String, String>;

/// `Persisted` -> JSON nesnesi (Python `Dict[str, str]`).
pub fn persisted_json(p: &Persisted) -> Value {
    Value::Object(
        p.iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect(),
    )
}

/// Git kapısı: `Ok(true)` = çıkış kodu 0. `Err` = çalıştırılamadı ya da zaman aşımı (Python `OSError`/`SubprocessError`).
pub trait GitPort {
    /// `git -C cwd add -- path` (zaman aşımı 20 sn).
    fn add(&mut self, cwd: &str, path: &str) -> Result<bool, String>;
    /// `git -C cwd commit -q -m message -- path` (zaman aşımı 30 sn).
    fn commit(&mut self, cwd: &str, message: &str, path: &str) -> Result<bool, String>;
}

/// Gerçek git: çıktı atılır, zaman aşımında çocuk sonlandırılır.
pub struct GitCli;

pub(crate) fn run_git(cwd: &str, args: &[&str], timeout: Duration) -> Result<bool, String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    wait_git(&mut child, timeout)
}

/// Kısa çıktılı (tek satır) salt okuma git komutu: stdout; hata, çıkış kodu != 0 ya da zaman aşımı `None`.
pub(crate) fn git_line(cwd: &str, args: &[&str], timeout: Duration) -> Option<String> {
    use std::io::Read;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if !wait_git(&mut child, timeout).ok()? {
        return None;
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out)
}

#[allow(clippy::disallowed_methods)] // yalnız çağıranın kendi başlattığı git çocuğu (zaman aşımı)
fn wait_git(child: &mut std::process::Child, timeout: Duration) -> Result<bool, String> {
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Ok(st.success()),
            Ok(None) => {
                if t0.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timeout".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

impl GitPort for GitCli {
    fn add(&mut self, cwd: &str, path: &str) -> Result<bool, String> {
        run_git(cwd, &["add", "--", path], Duration::from_secs(20))
    }
    fn commit(&mut self, cwd: &str, message: &str, path: &str) -> Result<bool, String> {
        run_git(
            cwd,
            &["commit", "-q", "-m", message, "--", path],
            Duration::from_secs(30),
        )
    }
}

/// Kimlik/tick anlık görüntüsü girdileri.
pub struct PersistCtx<'a> {
    pub store: &'a StoreWriter,
    /// `steward_config(sid)` (`sid`, `lang`)
    pub cfg: &'a Config,
    /// uzak kapı girdileri (`remote_actions`, kayıtlı host adları, dünya)
    pub env: &'a DocEnv<'a>,
    /// `_cwd_resolver()` (proje -> yerel klasör, "" = yok)
    pub cwd_of: &'a dyn Fn(&str) -> String,
    /// `_ownership_index()["hosts"].get(proje)` ("" = yok ya da indeks okunamadı)
    pub index_host: &'a dyn Fn(&str) -> String,
    /// `time.time()`
    pub now: f64,
}

/// Dış kapılar.
pub struct PersistPorts<'a> {
    pub io: &'a mut dyn RemoteIo,
    pub git: &'a mut dyn GitPort,
    /// `_notify(cfg, text)`
    pub notify: &'a mut dyn FnMut(&str) -> bool,
    /// `diag_log(ad, **alanlar)`
    pub diag: &'a mut dyn FnMut(&str, Value),
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// `time.strftime("%Y-%m-%d")` (yerel saat).
fn local_date(now: f64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(now as i64, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn head_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// py `_persist_retryable`: yazım geçici bir nedenle mi kaldı (yerel: disk dolu/izin; ayar/kayıt eksikliği kalıcıdır).
pub fn persist_retryable(env: &DocEnv<'_>, out: &Persisted, host: &str) -> bool {
    if host.is_empty() {
        return out.values().any(|v| v == "failed");
    }
    if !env.known_hosts.contains(host) || !env.remote_actions {
        return false;
    }
    out.values()
        .any(|v| PERSIST_TRANSIENT.contains(&v.as_str()))
}

/// py `_persist_queue`: `state.persist_retry[qid]` yaz (`None` = sil; kayıt yoksa dosyaya dokunulmaz).
pub fn persist_queue(
    store: &StoreWriter,
    qid: &str,
    entry: Option<Map<String, Value>>,
) -> Result<(), String> {
    store
        .edit_state_if(|st| {
            let mut queue = match st.get("persist_retry") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            match entry {
                None => {
                    if queue.shift_remove(qid).is_none() {
                        return false;
                    }
                }
                Some(e) => {
                    queue.insert(qid.to_string(), Value::Object(e));
                }
            }
            st.insert("persist_retry".into(), Value::Object(queue));
            true
        })
        .map(|_| ())
}

/// py `_persist_failed_notify`: beyin cevabında yazılamayan not sahibi rahatsız etmez.
pub fn persist_failed_notify(
    c: &PersistCtx<'_>,
    p: &mut PersistPorts<'_>,
    q: &Question,
    why: &str,
    retrying: bool,
) {
    if q.answered_by == "brain" {
        return;
    }
    let sid = &c.cfg.sid;
    let ans = head_chars(&q.answer, 160);
    let text = if c.cfg.lang != "en" {
        let tail = if retrying {
            " (arka planda yeniden deneniyor; yapman gereken bir şey yok)"
        } else {
            ""
        };
        format!(
            "[{sid}] Cevabın {} projesinin TOBEDECIDED.md'sine YAZILAMADI ({why}){tail}: [{}] {ans}",
            q.project, q.id
        )
    } else {
        let tail = if retrying {
            " (still retrying in the background; nothing to do)"
        } else {
            ""
        };
        format!(
            "[{sid}] Your answer for {} could NOT be written to TOBEDECIDED.md ({why}){tail}: [{}] {ans}",
            q.project, q.id
        )
    };
    (p.notify)(&text);
}

/// py `_persist_owner_answer`: `{"tbd": ..., "todo": ...}` (+ `"retry": "queued"`): `written | already | skipped | remote_* | no_folder
/// | failed`. Asla fırlatmaz (hata `diag` + o ana dek dolu sonuç).
pub fn persist_owner_answer(
    c: &PersistCtx<'_>,
    p: &mut PersistPorts<'_>,
    q: &Question,
    retry: bool,
) -> Persisted {
    let mut out = Persisted::new();
    out.insert("tbd".into(), "failed".into());
    out.insert("todo".into(), "skipped".into());
    if let Err(e) = persist_inner(c, p, q, retry, &mut out) {
        (p.diag)("answer_persist_failed", json!({"id": q.id, "error": e}));
    }
    out
}

fn persist_inner(
    c: &PersistCtx<'_>,
    p: &mut PersistPorts<'_>,
    q: &Question,
    retry: bool,
    out: &mut Persisted,
) -> Result<(), String> {
    let sid = c.store.sid_str();
    let projects = c.store.reader().projects(&sid)?;
    let mut host = projects
        .get(&q.project)
        .map(|pr| pr.host.clone())
        .unwrap_or_default();
    if host.is_empty() {
        host = (c.index_host)(&q.project);
    }
    let date = local_date(c.now);
    type Edit<'e> = Box<dyn Fn(&str) -> Option<String> + 'e>;
    let want_todo = answer_has_action(&q.answer);
    // TBD'de bu sorunun ÖNCEKİ cevabı vardı, sahip değiştirdi (yeniden denemede TBD çoktan güncel olabilir)
    let changed = std::cell::Cell::new(false);
    let jobs: [(&str, &str, Edit<'_>); 2] = [
        (
            "tbd",
            "TOBEDECIDED.md",
            Box::new(|t: &str| {
                let new = tbd_insert_answer(t, &q.id, &q.text, &q.answer, &date);
                // kimliğin yalnız anılması önceki cevap değildir
                let mark = format!("[{}]", q.id);
                let had = t
                    .split('\n')
                    .any(|l| l.contains(&mark) && l.contains("Sahip cevabı"));
                if had && (new.is_some() || retry) {
                    changed.set(true);
                }
                new
            }),
        ),
        (
            "todo",
            "TODO.md",
            // kısa yeni cevap ("B") satır AÇMAZ ama eski cevabın satırını günceller
            Box::new(|t: &str| {
                if want_todo || t.contains(&format!("(sahip cevabı {},", q.id)) {
                    todo_insert_answer(t, &q.id, &q.answer, &date)
                } else {
                    None
                }
            }),
        ),
    ];
    for (key, fname, edit) in &jobs {
        if *key == "todo" && !want_todo && !changed.get() {
            continue;
        }
        if !host.is_empty() {
            let r = remote_edit_doc(c.env, &mut *p.io, &host, &q.project, fname, &**edit);
            out.insert((*key).into(), r.into());
            continue;
        }
        let cwd = (c.cwd_of)(&q.project);
        if cwd.is_empty() || !Path::new(&cwd).is_dir() {
            out.insert((*key).into(), "no_folder".into());
            continue;
        }
        // biri yazılamazsa öteki yine denenir; sonuç aşağıda bildirim/yeniden denemeye girer
        let step = doc_write_path(&cwd, fname)
            .ok_or_else(|| "document link leaves the project".to_string())
            .and_then(|real| {
                let new = edit(&read_doc(&real)?);
                if let Some(new) = &new {
                    write_doc(&real, new)?;
                }
                Ok((real, new.is_some()))
            });
        let real = match step {
            Ok((real, true)) => real,
            Ok((_, false)) => {
                out.insert((*key).into(), "already".into());
                continue;
            }
            Err(e) => {
                (p.diag)(
                    "answer_persist_failed",
                    json!({"id": q.id, "project": q.project, "file": fname, "error": e}),
                );
                out.insert((*key).into(), "failed".into());
                continue;
            }
        };
        out.insert((*key).into(), "written".into());
        // yalnız bu dosya, açık yolla; izlenmiyorsa/dışlanmışsa add başarısız olur ve commit atlanır; git hatası yutulur
        let rp = real.to_string_lossy().into_owned();
        if let Ok(true) = p.git.add(&cwd, &rp) {
            let _ = p
                .git
                .commit(&cwd, &format!("{fname}: sahip cevabı [{}]", q.id), &rp);
        }
    }
    c.store.log(
        "answer_persisted",
        vec![
            ("id", Json::from(q.id.as_str())),
            ("project", Json::from(q.project.as_str())),
            ("tbd", Json::from(out["tbd"].as_str())),
            ("todo", Json::from(out["todo"].as_str())),
        ],
        c.now,
    );
    if !retry {
        if persist_retryable(c.env, out, &host) {
            let mut e = Map::new();
            e.insert("first".into(), Value::from(c.now));
            e.insert("next".into(), Value::from(c.now + 60.0));
            e.insert("tries".into(), Value::from(0));
            match persist_queue(c.store, &q.id, Some(e)) {
                Ok(()) => {
                    out.insert("retry".into(), "queued".into());
                    return Ok(());
                }
                // disk dolu: kuyruk da yazılamadı, sahip hemen bilsin
                Err(e) => (p.diag)(
                    "answer_persist_queue_failed",
                    json!({"id": q.id, "error": e}),
                ),
            }
        }
        if !matches!(out["tbd"].as_str(), "written" | "already") {
            let why = out["tbd"].clone();
            persist_failed_notify(c, p, q, &why, false);
        } else if out["todo"] == "failed" {
            persist_failed_notify(c, p, q, "TODO.md failed", false);
        }
    }
    Ok(())
}

/// py `_persist_if_due`: cevaplanmış soru projenin dosyasına yazılmalı mı: evetse `persist_owner_answer`, değilse boş. TEK kapı: panel,
/// telefon sayfası ve CLI aynı kuralı kullanır (beyin yalnız eylem taşıyan, dürtme olmayan cevapta).
pub fn persist_if_due(c: &PersistCtx<'_>, p: &mut PersistPorts<'_>, q: &Question) -> Persisted {
    if q.status == "open"
        || q.project.is_empty()
        || q.source == "reviewer-where"
        || !PERSIST_ANSWERERS.contains(&q.answered_by.as_str())
    {
        return Persisted::new();
    }
    if q.answered_by == "brain" && (!answer_has_action(&q.answer) || directive_is_nudge(&q.answer))
    {
        return Persisted::new();
    }
    persist_owner_answer(c, p, q, false)
}

/// py `http_answer`ın `persist_only` kolu (CLI cevabı depoya kendi yazdı; dosya yazımı bu süreçte). `Ok(None)` = `persist_only` yok
/// (çağıran tam `http_answer` yoluna, G4, devam eder).
pub fn http_answer_persist_only(
    c: &PersistCtx<'_>,
    p: &mut PersistPorts<'_>,
    data: &Value,
) -> Result<Option<Value>, String> {
    if !data.get("persist_only").is_some_and(pyc::truthy) {
        return Ok(None);
    }
    let id = match data.get("id") {
        Some(v) if pyc::truthy(v) => pyc::str_of(v),
        _ => String::new(),
    };
    let qs = c.store.reader().questions(&c.store.sid_str())?;
    let Some(q) = qs
        .into_iter()
        .find(|x| x.id == id)
        .filter(|x| x.status != "open")
    else {
        return Ok(Some(
            json!({"ok": false, "error": "unknown or unanswered question id"}),
        ));
    };
    let persisted = persist_if_due(c, p, &q);
    Ok(Some(
        json!({"ok": true, "persisted": persisted_json(&persisted)}),
    ))
}

fn num(e: &Map<String, Value>, k: &str) -> Result<f64, String> {
    match e.get(k) {
        Some(v) if pyc::truthy(v) => {
            pyc::to_float(v).ok_or_else(|| format!("could not convert {k} to float"))
        }
        _ => Ok(0.0),
    }
}

const OK_RESULTS: [&str; 3] = ["written", "already", "skipped"];

/// py `_persist_retry_step_inner(sid, now)`: kuyruktaki EN ESKİ vadesi gelmiş uzak cevap yazımını bir kez dener (tick kilidi
/// tutulmaz; `python_gate` çağıranda). `c.now` = `now`. Python'da fırlayan hata `Err`.
pub fn persist_retry_step(c: &PersistCtx<'_>, p: &mut PersistPorts<'_>) -> Result<(), String> {
    let now = c.now;
    let sid = c.store.sid_str();
    let state = c.store.reader().state(&sid)?;
    let queue = match state.get("persist_retry") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let mut due: Vec<(f64, String)> = Vec::new();
    for (qid, e) in &queue {
        let em = e.as_object().cloned().unwrap_or_default();
        let next = num(&em, "next")?;
        if next <= now {
            due.push((next, qid.clone()));
        }
    }
    due.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    let Some((_, qid)) = due.first().cloned() else {
        return Ok(());
    };
    let mut entry = queue[&qid].as_object().cloned().unwrap_or_default();
    let found = c
        .store
        .reader()
        .questions(&sid)?
        .into_iter()
        .find(|x| x.id == qid);
    let Some(q) = found.filter(|x| x.status != "open") else {
        return persist_queue(c.store, &qid, None);
    };
    let tries = match entry.get("tries") {
        Some(v) if pyc::truthy(v) => pyc::to_int(v).ok_or("invalid literal for int()")?,
        _ => 0,
    } + 1;
    entry.insert("tries".into(), Value::from(tries));
    let backoff = (60.0 * 2f64.powi(tries.min(4) as i32)).min(REMOTE_BACKOFF_SECONDS);
    entry.insert("next".into(), Value::from(now + backoff));
    persist_queue(c.store, &qid, Some(entry.clone()))?; // denemeden ÖNCE: çökse de aynı madde hemen yeniden dönmez
    let out = persist_owner_answer(c, p, &q, true);
    if out.values().all(|v| OK_RESULTS.contains(&v.as_str())) {
        return persist_queue(c.store, &qid, None);
    }
    let first = match entry.get("first") {
        Some(v) if pyc::truthy(v) => pyc::to_float(v).ok_or("could not convert first to float")?,
        _ => now,
    };
    let age = now - first;
    let why = out
        .iter()
        .filter(|(_, v)| !OK_RESULTS.contains(&v.as_str()))
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ");
    if age >= PERSIST_GIVE_UP_SECONDS {
        persist_queue(c.store, &qid, None)?;
        c.store.log(
            "answer_persist_gave_up",
            vec![
                ("id", Json::from(q.id.as_str())),
                ("project", Json::from(q.project.as_str())),
                ("tries", jv(&Value::from(tries))),
                ("result", Json::from(why.as_str())),
            ],
            now,
        );
        persist_failed_notify(c, p, &q, &why, false);
    } else if age >= PERSIST_NOTIFY_SECONDS && !entry.get("notified").is_some_and(pyc::truthy) {
        entry.insert("notified".into(), Value::Bool(true));
        persist_queue(c.store, &qid, Some(entry))?;
        persist_failed_notify(c, p, &q, &why, true);
    }
    Ok(())
}
