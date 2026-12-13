//! C8a tickctx (T10) paritesi: `fixtures/c8a/web_steward.<işlev>.jsonl.gz` (`parity/c8a_tickctx.py` GERÇEK `web_steward` /
//! `usage_poll` işlevlerinden üretir: G/Ç sahte, çağrı günlüğü kaydedilir). Rust aynı girdide aynı sonucu ve aynı G/Ç günlüğünü
//! üretmelidir. Hata metinleri: sahte G/Ç istisnası `repr`i (çağıranın kurduğu) birebir; iç bozuk değer (`BadValue`) hatasında
//! yalnız tür öneki (`jobs:`/`review:`) kıyaslanır.
use crate::harness::{run_c8a, Case};
use cops_steward_core::tickctx::*;
use cops_steward_core::types::{Project, Question, SessionView};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

type Doc = Map<String, Value>;

macro_rules! c8a {
    ($py:literal, $name:ident, |$c:ident| $body:expr) => {
        #[test]
        fn $name() {
            run_c8a($py, |$c| $body);
        }
    };
}

fn spec_err(v: &Value, tag: &str) -> Option<String> {
    (v.as_str() == Some("raise")).then(|| format!("RuntimeError('boom-{tag}')"))
}

// ── _ready_check_of ──

struct ReadyFake {
    io: Map<String, Value>,
    heads: Vec<Value>,
    mono: Vec<f64>,
    log: Vec<Value>,
}

impl ReadyIo for ReadyFake {
    fn resolve_cwd(&mut self, project: &str) -> Result<String, String> {
        self.log.push(json!(["resolve", project]));
        let v = &self.io["resolve"];
        spec_err(v, "resolve").map_or_else(|| Ok(v.as_str().unwrap().to_string()), Err)
    }
    fn realpath(&mut self, p: &str) -> Result<String, String> {
        self.log.push(json!(["realpath", p]));
        let v = self.io["realpath"].get(p).unwrap_or_else(|| panic!("realpath kaydı yok: {p:?}"));
        let s = v.as_str().unwrap();
        s.strip_prefix("raise:").map_or_else(|| Ok(s.to_string()), |e| Err(e.to_string()))
    }
    fn is_file(&mut self, p: &str) -> bool {
        self.log.push(json!(["isfile", p]));
        self.io["isfile"].get(p).unwrap_or_else(|| panic!("isfile kaydı yok: {p:?}")).as_bool().unwrap()
    }
    fn files_gate(&mut self, host: &str) -> Result<bool, String> {
        self.log.push(json!(["gate", host]));
        let v = self.io.get("gate").and_then(|g| g.get(host)).cloned().unwrap_or(json!(true));
        spec_err(&v, "gate").map_or_else(|| Ok(cops_steward_core::pyc::truthy(&v)), Err)
    }
    fn remote_ref(&mut self, host: &str, name: &str) -> Result<(String, String), String> {
        self.log.push(json!(["ref", host, name]));
        let v = self.io.get("ref").and_then(|g| g.get(host)).cloned().unwrap_or(json!(["", ""]));
        if let Some(e) = spec_err(&v, "ref") {
            return Err(e);
        }
        Ok((v[0].as_str().unwrap().into(), v[1].as_str().unwrap().into()))
    }
    fn file_head(&mut self, host: &str, target: &str, path: &str, budget: f64) -> Result<bool, String> {
        self.log.push(json!(["head", host, target, path, budget]));
        let v = if self.heads.is_empty() { json!(true) } else { self.heads.remove(0) };
        spec_err(&v, "head").map_or_else(|| Ok(v.as_bool().unwrap()), Err)
    }
    fn monotonic(&mut self) -> f64 {
        self.log.push(json!(["mono"]));
        if self.mono.is_empty() {
            0.0
        } else {
            self.mono.remove(0)
        }
    }
}

c8a!("web_steward._ready_check_of", ready_check_of, |c| {
    let io: Map<String, Value> = c.arg("io");
    let project: Option<Project> = c.opt("project");
    let mut fake = ReadyFake {
        heads: io.get("heads").and_then(Value::as_array).cloned().unwrap_or_default(),
        mono: io
            .get("mono")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|x| x.as_f64().unwrap()).collect())
            .unwrap_or_default(),
        io,
        log: Vec::new(),
    };
    let mut chk = ReadyCheck::new();
    let ops: Vec<Value> = c.arg("ops");
    let mut rets = Vec::new();
    for op in ops {
        fake.log.clear();
        let view: SessionView = serde_json::from_value(op["view"].clone()).unwrap();
        let paths: Vec<String> = serde_json::from_value(op["paths"].clone()).unwrap();
        let proj = project.as_ref().filter(|p| p.name == view.project());
        let (out, diag) = chk.check(&view, proj, &paths, &mut fake);
        let diag: Vec<Value> = diag.into_iter().map(|e| json!(["ready_check_failed", view.project(), e])).collect();
        rets.push(json!({"out": out, "log": fake.log, "diag": diag}));
    }
    json!(rets)
});

// ── _fresh_note_project ──

c8a!("web_steward._fresh_note_project", fresh_note_project_, |c| {
    let p: Project = c.arg("project");
    let docs: Map<String, Value> = c.arg("docs");
    let lang: String = c.arg("lang");
    let log = std::cell::RefCell::new(Vec::new());
    let read = |f: &str| {
        log.borrow_mut().push(json!(["doc", p.name, f]));
        let v = docs.get(f).cloned().unwrap_or(json!(""));
        spec_err(&v, f).map_or_else(|| Ok(v.as_str().unwrap().to_string()), Err)
    };
    let (got, diag) = fresh_note_project(&p, &lang, || read("TODO.md"), || read("DONE.md"));
    let same = matches!(got, std::borrow::Cow::Borrowed(_));
    let diag: Vec<Value> = diag.into_iter().map(|e| json!(["stale_note_check_failed", p.name, e])).collect();
    json!({"project": got.into_owned(), "same": same, "log": log.into_inner(), "diag": diag})
});

// ── _has_question_of ──

c8a!("web_steward._has_question_of", has_question_of_, |c| {
    let qs = &c.args["questions"];
    let list: Option<Vec<Question>> =
        (qs.as_str() != Some("raise")).then(|| serde_json::from_value(qs.clone()).unwrap());
    let gate = has_question_of(list.as_deref().ok_or(()));
    let probe: Vec<String> = c.arg("probe");
    let mut m = Map::new();
    for p in probe {
        m.insert(p.clone(), json!(gate.has(&p)));
    }
    Value::Object(m)
});

// ── _close_ctx ──

struct CloseFake<'a> {
    c: &'a Case,
    log: Vec<Value>,
}

impl CloseFake<'_> {
    fn spec(&self, k: &str) -> &Value {
        &self.c.args[k]
    }
    fn list<T: serde::de::DeserializeOwned>(&mut self, k: &str, tag: &str) -> Result<T, String> {
        self.log.push(json!([k]));
        let v = self.spec(k).clone();
        spec_err(&v, tag).map_or_else(|| Ok(serde_json::from_value(v).unwrap()), Err)
    }
}

impl CloseIo for CloseFake<'_> {
    fn questions(&mut self) -> Result<Vec<Question>, String> {
        self.list("questions", "questions")
    }
    fn answers(&mut self) -> Result<Vec<Question>, String> {
        self.list("answers", "answers")
    }
    fn jobs(&mut self) -> Result<Vec<Doc>, String> {
        self.list("jobs", "jobs")
    }
    fn reviewer_ids(&mut self) -> Result<Vec<String>, String> {
        let mut v: Vec<String> = self.list("reviewer_ids", "rids")?;
        v.sort();
        v.dedup();
        Ok(v)
    }
    fn findings(&mut self, rsid: &str) -> Result<Vec<Value>, String> {
        self.log.push(json!(["findings", rsid]));
        let v = self.spec("findings").get(rsid).cloned().unwrap_or(json!({}));
        if let Some(e) = spec_err(&v, "findings") {
            return Err(e);
        }
        Ok(v.as_object().unwrap().values().cloned().collect())
    }
    fn advance_candidates(&mut self) -> Result<Vec<Doc>, String> {
        self.list("advance", "advance")
    }
    fn running_keys(&mut self) -> Result<Vec<String>, String> {
        self.list("running", "running")
    }
    fn lessons(&mut self) -> Result<(Vec<cops_steward_core::lessons::Lesson>, Vec<Doc>), String> {
        let ls = self.list("lessons", "lessons")?;
        let states: Vec<Doc> = serde_json::from_value(self.spec("states").clone()).unwrap();
        Ok((ls, states))
    }
}

fn err_kinds(v: &Value) -> Value {
    // `boom` = sahte G/Ç (repr birebir); başka = iç bozuk değer (yalnız önek)
    json!(v
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let s = e.as_str().unwrap();
            if s.contains("boom-") {
                s.to_string()
            } else {
                format!("{}:<iç>", s.split(':').next().unwrap())
            }
        })
        .collect::<Vec<_>>())
}

#[test]
fn close_ctx_() {
    run_c8a("web_steward._close_ctx", |c| {
        let mut fake = CloseFake { c, log: Vec::new() };
        let level: i64 = c.arg("level");
        let lp: String = c.arg("lessons_project");
        let ctx = close_ctx(level, &lp, 1_000_000.0, &mut fake);
        let mut doc = ctx.to_doc();
        doc["errors"] = err_kinds(&doc["errors"]);
        json!({"ctx": doc, "log": fake.log})
    });
}

// ── usage_poll ──

c8a!("web_steward.usage_poll.normalize_mode", normalize_mode_, |c| json!(normalize_mode(&c.args["value"])));

c8a!("web_steward.usage_poll.due", usage_due_, |c| {
    let kinds: IndexMap<String, bool> = c.arg("kinds");
    let per_at: IndexMap<String, f64> = c.arg("per_at");
    json!(usage_due(&kinds, c.arg("now"), &per_at))
});

c8a!("web_steward.usage_poll.tick", usage_poll_tick, |c| {
    let seed: Map<String, Value> = c.arg("seed");
    let mut st = UsagePoll {
        at: seed.get("at").and_then(Value::as_f64).unwrap_or(0.0),
        providers: seed.get("providers").and_then(Value::as_object).cloned().unwrap_or_default(),
        per_at: seed.get("per_at").map(|v| serde_json::from_value(v.clone()).unwrap()).unwrap_or_default(),
        busy: seed.get("busy").and_then(Value::as_bool).unwrap_or(false),
    };
    let ops: Vec<Value> = c.arg("ops");
    let mut pending: Vec<(f64, Value)> = Vec::new();
    let mut rets = Vec::new();
    for op in ops {
        let ret = if op[0] == "tick" {
            let kinds: IndexMap<String, bool> = serde_json::from_value(op[2].clone()).unwrap();
            let now = op[3].as_f64().unwrap();
            let started = st.begin(&op[1], &kinds, now).is_some();
            if started {
                pending.push((now, op[4].clone()));
            }
            json!(started)
        } else {
            if !pending.is_empty() {
                let (t, res) = pending.remove(0);
                st.finish(t, if res == "raise" { Err(()) } else { Ok(res) });
            }
            Value::Null
        };
        rets.push(json!({"ret": ret, "state": {"at": st.at, "providers": st.providers, "per_at": st.per_at, "busy": st.busy}}));
    }
    json!(rets)
});

c8a!("web_steward.usage_tick", usage_tick_, |c| {
    let hook: bool = c.arg("hook");
    let raises: bool = c.arg("raises");
    let called = usage_tick_gate(hook, &c.args["mode"]);
    let diag: Vec<Value> =
        if called && raises { vec![json!(["steward_usage_tick_failed", "RuntimeError('boom-tick')"])] } else { vec![] };
    json!({"called": called, "diag": diag})
});

// ── _tick_round_inner ──

struct RoundFake<'a> {
    c: &'a Case,
    raises: Vec<String>,
    log: Vec<Value>,
}

impl RoundFake<'_> {
    fn simple(&mut self, name: &str, key: Option<&str>) -> Result<(), String> {
        let mut e = vec![json!(name)];
        e.extend(key.map(|k| json!(k)));
        self.log.push(Value::Array(e));
        let k = key.map_or_else(|| name.to_string(), |k| format!("{name}:{k}"));
        if self.raises.contains(&k) {
            return Err(format!("RuntimeError({})", cops_steward_core::pyc::repr_str(&format!("boom-{k}"))));
        }
        Ok(())
    }
    fn boom(tag: &str) -> String {
        format!("RuntimeError({})", cops_steward_core::pyc::repr_str(&format!("boom-{tag}")))
    }
}

impl RoundIo for RoundFake<'_> {
    fn quota_tick(&mut self) {
        let _ = self.simple("quota_tick", None);
    }
    fn usage_tick(&mut self) {
        let _ = self.simple("usage_tick", None);
    }
    fn cost_watch(&mut self) -> Result<(), String> {
        self.simple("cost_watch", None)
    }
    fn disk_watch(&mut self) -> Result<(), String> {
        self.simple("disk_watch", None)
    }
    fn config(&mut self, sid: &str) -> Result<(String, bool), String> {
        self.log.push(json!(["config", sid]));
        let v = self.c.args["cfg"].get(sid).cloned().unwrap_or(json!(["", true]));
        if v == "raise" {
            return Err(Self::boom(&format!("cfg-{sid}")));
        }
        Ok((v[0].as_str().unwrap().into(), v[1].as_bool().unwrap()))
    }
    fn review_tick(&mut self, sid: &str) -> Result<Doc, String> {
        self.log.push(json!(["review_tick", sid]));
        match self.c.args["reviews"].get(sid) {
            Some(Value::String(s)) if s == "raise" => Err(Self::boom(&format!("review-{sid}"))),
            Some(Value::Object(o)) => Ok(o.clone()),
            _ => Ok(Doc::new()),
        }
    }
    fn mark_reviewer_tick(&mut self, sid: &str) -> Result<(), String> {
        self.simple("mark", Some(sid))
    }
    fn auto_review_verify(&mut self, sid: &str) -> Result<(), String> {
        self.simple("verify", Some(sid))
    }
    fn review_disable(&mut self, sid: &str) -> Result<(), String> {
        self.simple("disable", Some(sid))
    }
    fn tick_once(&mut self, sid: &str, starts_left: i64) -> Result<Doc, String> {
        self.log.push(json!(["tick_once", sid, starts_left]));
        match self.c.args["ticks"].get(sid) {
            Some(Value::String(s)) if s == "raise" => Err(Self::boom(&format!("tick-{sid}"))),
            Some(Value::Object(o)) => Ok(o.clone()),
            _ => Ok(json!({"ok": true}).as_object().unwrap().clone()),
        }
    }
    fn cards_round(&mut self, enabled: &[String]) -> Result<(), String> {
        self.log.push(json!(["cards", enabled]));
        if self.raises.iter().any(|r| r == "cards") {
            return Err(Self::boom("cards"));
        }
        Ok(())
    }
    fn shutdown_tick(&mut self, sid: &str) -> Result<(), String> {
        self.simple("shutdown", Some(sid))
    }
    fn passive_prepare(&mut self, first: &str) -> Result<(), String> {
        self.config(first)?;
        self.log.push(json!(["views"]));
        if self.raises.iter().any(|r| r == "prepare") {
            return Err(Self::boom("prepare"));
        }
        self.log.push(json!(["index"]));
        Ok(())
    }
    fn passive_scan(&mut self, sid: &str) -> Result<(), String> {
        self.log.push(json!(["passive", sid]));
        let k = format!("passive:{sid}");
        if self.raises.contains(&k) {
            return Err(Self::boom(&k));
        }
        Ok(())
    }
    fn diag(&mut self, name: &str, fields: Value) {
        self.log.push(json!(["diag", name, fields]));
    }
    fn log_event(&mut self, name: &str, sid: &str, fields: Value) {
        self.log.push(json!(["event", name, sid, fields]));
    }
}

c8a!("web_steward._tick_round_inner", tick_round_, |c| {
    let mut fake = RoundFake { c, raises: c.arg("raises"), log: Vec::new() };
    let sids: Vec<String> = c.arg("sids");
    let res = tick_round(c.arg("base"), &sids, &mut fake);
    json!({"results": res, "log": fake.log})
});
