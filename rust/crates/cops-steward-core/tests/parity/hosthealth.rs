//! C8a hosthealth paritesi: `fixtures/c8a/web_steward.<işlev>.jsonl.gz` (`parity/c8a_hosthealth.py` GERÇEK `web_steward` işlevlerinden
//! üretir: `_remote`/`time.time`/`diag_log`/`sw.log_event`/`shutil`/`subprocess`/`notify_phone` sahte, çağrı günlüğü ve modül durumu
//! kaydedilir; `py/tests` sahneleri, elle kenarlar ve tohumlu rastgele zincirler). Rust makineleri aynı girdi zincirinde aynı günlüğü ve
//! durumu üretmelidir.
use crate::harness::run_c8a;
use cops_steward_core::hosthealth::*;
use cops_steward_core::types::{Config, World};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn set_of(v: &Value) -> BTreeSet<String> {
    strs(v).into_iter().collect()
}

fn health_from(v: &Value) -> HostHealth {
    let mut h = HostHealth::new();
    if let Some(o) = v.as_object() {
        for (k, e) in o {
            h.map.insert(
                k.clone(),
                HostEntry {
                    streak: e["streak"].as_i64().unwrap_or(0),
                    until: e["until"].as_f64().unwrap_or(0.0),
                    down: e["down"].as_bool().unwrap_or(false),
                },
            );
        }
    }
    h
}

fn health_json(h: &HostHealth) -> Value {
    let mut m = Map::new();
    for (k, e) in &h.map {
        m.insert(k.clone(), json!({"streak": e.streak, "until": e.until, "down": e.down}));
    }
    Value::Object(m)
}

/// `ws._remote` + `time.time` sahtesi: `cache` (`status`), `probes` (`true`/`false`; `"skip"`/`"raise"`/eksik = `None`), `times`.
struct Fake {
    cache: Map<String, Value>,
    probes: Map<String, Value>,
    times: Vec<f64>,
    ti: usize,
    log: Vec<Value>,
}

impl Fake {
    fn new(c: &crate::harness::Case, times: Vec<f64>) -> Self {
        Fake {
            cache: c.opt::<Map<String, Value>>("cache").unwrap_or_default(),
            probes: c.opt::<Map<String, Value>>("probes").unwrap_or_default(),
            times,
            ti: 0,
            log: Vec::new(),
        }
    }
}

impl RemoteIo for Fake {
    fn status(&mut self, host: &str) -> Option<Value> {
        self.log.push(json!(["status", host]));
        self.cache.get(host).filter(|v| !v.is_null()).cloned()
    }
    fn probe(&mut self, host: &str) -> Option<bool> {
        self.log.push(json!(["probe", host]));
        self.probes.get(host).and_then(Value::as_bool)
    }
    fn time(&mut self) -> f64 {
        self.log.push(json!(["time"]));
        let t = self.times.get(self.ti).copied().unwrap_or(f64::NAN);
        self.ti += 1;
        t
    }
}

fn rt_view(rt: &RemoteTick) -> (Value, Value) {
    let mut m = Map::new();
    for (h, st) in &rt.statuses {
        m.insert(h.clone(), st.clone().unwrap_or(Value::Null));
    }
    (Value::Object(m), json!(rt.fresh))
}

/// py: web_steward.REMOTE_STALE_SECONDS, web_steward.REMOTE_READ_BUDGET_SECONDS, web_steward.MAX_REMOTE_CARDS_PER_TICK, web_steward.REMOTE_CARD_BUDGET_SECONDS, web_steward.READY_REMOTE_TIMEOUT_SECONDS, web_steward.REMOTE_DESTRUCTIVE_KINDS, web_steward.MAX_DESTRUCTIVE_PER_HOST, web_steward.REMOTE_STOP_TIMEOUT_SECONDS, web_steward.REMOTE_INPUT_TIMEOUT_SECONDS, web_steward.REMOTE_HANDOVER_TIMEOUT_SECONDS, web_steward.REMOTE_START_TIMEOUT_SECONDS, web_steward.REMOTE_READY_UNKNOWN_POLLS, web_steward.REMOTE_READY_POLL_SECONDS, web_steward.REMOTE_BORN_TOLERANCE_SECONDS, web_steward.REMOTE_BACKOFF_TICKS, web_steward.REMOTE_BACKOFF_SECONDS, web_steward.REMOTE_DENIED_DEDUP_SECONDS, web_steward.REMOTE_PROBES_PER_TICK, web_steward.DISK_WARN_PCT, web_steward.DISK_REARM_PCT
#[test]
fn hosthealth_constants_match_python() {
    run_c8a("web_steward.hosthealth_consts", |_| {
        json!({"REMOTE_STALE_SECONDS": REMOTE_STALE_SECONDS, "REMOTE_READ_BUDGET_SECONDS": REMOTE_READ_BUDGET_SECONDS,
               "MAX_REMOTE_CARDS_PER_TICK": MAX_REMOTE_CARDS_PER_TICK, "REMOTE_CARD_BUDGET_SECONDS": REMOTE_CARD_BUDGET_SECONDS,
               "READY_REMOTE_TIMEOUT_SECONDS": READY_REMOTE_TIMEOUT_SECONDS, "REMOTE_DESTRUCTIVE_KINDS": REMOTE_DESTRUCTIVE_KINDS,
               "MAX_DESTRUCTIVE_PER_HOST": MAX_DESTRUCTIVE_PER_HOST, "REMOTE_STOP_TIMEOUT_SECONDS": REMOTE_STOP_TIMEOUT_SECONDS,
               "REMOTE_INPUT_TIMEOUT_SECONDS": REMOTE_INPUT_TIMEOUT_SECONDS, "REMOTE_HANDOVER_TIMEOUT_SECONDS": REMOTE_HANDOVER_TIMEOUT_SECONDS,
               "REMOTE_START_TIMEOUT_SECONDS": REMOTE_START_TIMEOUT_SECONDS, "REMOTE_READY_UNKNOWN_POLLS": REMOTE_READY_UNKNOWN_POLLS,
               "REMOTE_READY_POLL_SECONDS": REMOTE_READY_POLL_SECONDS, "REMOTE_BORN_TOLERANCE_SECONDS": REMOTE_BORN_TOLERANCE_SECONDS,
               "REMOTE_BACKOFF_TICKS": REMOTE_BACKOFF_TICKS, "REMOTE_BACKOFF_SECONDS": REMOTE_BACKOFF_SECONDS,
               "REMOTE_DENIED_DEDUP_SECONDS": REMOTE_DENIED_DEDUP_SECONDS, "REMOTE_PROBES_PER_TICK": REMOTE_PROBES_PER_TICK,
               "DISK_WARN_PCT": DISK_WARN_PCT, "DISK_REARM_PCT": DISK_REARM_PCT})
    });
}

/// py: web_steward._host_fresh
#[test]
fn host_fresh_vectors() {
    run_c8a("web_steward._host_fresh", |c| {
        let st = c.args.get("st").filter(|v| !v.is_null());
        match host_fresh(st, c.arg("now")) {
            Ok(b) => json!(b),
            Err(PyError) => json!("raise"),
        }
    });
}

/// py: web_steward._HOST_HEALTH, web_steward._backing_off, web_steward._clear_backoff, web_steward._remote_tick_done
#[test]
fn host_health_vectors() {
    run_c8a("web_steward._HOST_HEALTH", |c| {
        let mut h = health_from(&c.args["seed"]);
        let ops: Vec<Vec<Value>> = c.arg("ops");
        let mut outs = Vec::new();
        for op in &ops {
            let ret = match op[0].as_str().unwrap_or("") {
                "backing_off" => json!(h.backing_off(op[1].as_str().unwrap_or(""), op[2].as_f64().unwrap_or(f64::NAN))),
                "clear" => json!(h.clear_backoff(op[1].as_str().unwrap_or(""))),
                _ => {
                    let changes = {
                        let read_ok = op.get(4).map(set_of).unwrap_or_default();
                        h.tick_done(&set_of(&op[1]), &set_of(&op[2]), &read_ok, op[3].as_f64().unwrap_or(f64::NAN))
                    };
                    Value::Array(changes.iter().map(|ch| Value::Object(ch.event_fields())).collect())
                }
            };
            outs.push(json!({"ret": ret, "health": health_json(&h)}));
        }
        json!(outs)
    });
}

/// py: web_steward._remote_snapshot
#[test]
fn remote_snapshot_vectors() {
    run_c8a("web_steward._remote_snapshot", |c| {
        let hosts = strs(&c.args["hosts"]);
        let health = health_from(&c.args["health"]);
        let mut io = Fake::new(c, Vec::new());
        match RemoteTick::snapshot(hosts.iter().map(String::as_str), c.arg("now"), &mut io, &health) {
            Ok(rt) => {
                let (statuses, fresh) = rt_view(&rt);
                json!({"ok": true, "log": io.log, "statuses": statuses, "fresh": fresh})
            }
            Err(PyError) => json!({"ok": false, "log": io.log, "statuses": null, "fresh": null}),
        }
    });
}

fn tick_from(v: &Value) -> RemoteTick {
    let mut rt = RemoteTick::new(v["now"].as_f64().unwrap_or(0.0));
    if let Some(o) = v["statuses"].as_object() {
        for (h, st) in o {
            rt.statuses.insert(h.clone(), if st.is_null() { None } else { Some(st.clone()) });
        }
    }
    rt.fresh = set_of(&v["fresh"]);
    rt
}

/// py: web_steward._RemoteTick.refresh
#[test]
fn remote_tick_refresh_vectors() {
    run_c8a("web_steward._RemoteTick.refresh", |c| {
        let mut rt = tick_from(&c.args["rt"]);
        let health = health_from(&c.args["health"]);
        let mut io = Fake::new(c, c.arg("times"));
        let ok = rt.refresh(&c.str("host"), &mut io, &health).is_ok();
        let (statuses, fresh) = rt_view(&rt);
        json!({"ok": ok, "log": io.log, "statuses": statuses, "fresh": fresh})
    });
}

/// py: web_steward._probe_stale_hosts, web_steward._RECOVERED_DOWN
#[test]
fn probe_stale_hosts_vectors() {
    run_c8a("web_steward._probe_stale_hosts", |c| {
        let mut rt = RemoteTick::new(1000.0);
        rt.statuses = tick_from(&json!({"now": 1000.0, "statuses": c.args["statuses"], "fresh": []})).statuses;
        rt.fresh = set_of(&c.args["fresh"]);
        let mut health = health_from(&c.args["health"]);
        let mut recovered = set_of(&c.args["recovered_down"]);
        let mut io = Fake::new(c, c.arg("times"));
        let got = probe_stale_hosts(&mut rt, &mut health, &mut recovered, &mut io);
        let (statuses, fresh) = rt_view(&rt);
        json!({"ret": match got { Ok(v) => json!(v), Err(PyError) => json!("raise") }, "log": io.log, "statuses": statuses, "fresh": fresh,
               "health": health_json(&health), "recovered_down": recovered})
    });
}

/// py: web_steward._with_availability
#[test]
fn with_availability_vectors() {
    run_c8a("web_steward._with_availability", |c| {
        let hosts: Map<String, Value> = c.arg("hosts");
        let world = World {
            hosts: hosts.iter().map(|(p, h)| (p.clone(), h.as_str().unwrap_or("").to_string())).collect(),
            unavailable: set_of(&c.args["unavailable"]),
            ..World::default()
        };
        let cfg = Config { mode: c.str("mode"), remote_actions: c.arg("remote_actions"), ..Config::default() };
        json!(with_availability(&world, &cfg, &set_of(&c.args["fresh"])).unavailable)
    });
}

/// py: web_steward._is_transport_error
#[test]
fn is_transport_error_vectors() {
    run_c8a("web_steward._is_transport_error", |c| {
        json!(is_transport_error(&c.str("host"), &c.args["parsed"], c.arg("status")))
    });
}

/// py: web_steward._remote_post
#[test]
fn remote_post_vectors() {
    run_c8a("web_steward._remote_post", |c| {
        let use_rt: bool = c.arg("use_rt");
        let mut rt = RemoteTick::new(0.0);
        rt.failed = set_of(&c.args["failed"]);
        rt.succeeded = set_of(&c.args["succeeded"]);
        let ops: Vec<Value> = c.arg("ops");
        let mut outs = Vec::new();
        for op in &ops {
            let (host, path) = (op["host"].as_str().unwrap_or(""), op["path"].as_str().unwrap_or(""));
            let body_has_host = op["body"].as_object().is_some_and(|b| b.contains_key("host"));
            let mut log: Vec<Value> = Vec::new();
            let ret = match remote_post_gate(host, body_has_host, use_rt.then_some(&rt)) {
                PostGate::BodyHasHost => json!("ValueError"),
                PostGate::HostDown(v) => v,
                PostGate::Send => {
                    log.push(json!(["post", path, host, op["body"], op["timeout"]]));
                    let io = &op["io"];
                    let res = match io.get("raise").and_then(Value::as_str) {
                        Some(repr) => {
                            remote_post_finish(host, path, PostIo::Raised { repr }, use_rt.then_some(&mut rt))
                        }
                        None => remote_post_finish(
                            host,
                            path,
                            PostIo::Reply {
                                parsed: &io["reply"][0],
                                status: io["reply"][1].as_i64().unwrap_or(i64::MIN),
                            },
                            use_rt.then_some(&mut rt),
                        ),
                    };
                    if let Some(d) = res.diag {
                        log.push(json!(["diag", "remote_transport_error", {"host": d.host, "path": d.path, "status": d.status, "error": d.error}]));
                    }
                    res.out
                }
            };
            let (failed, succeeded) =
                if use_rt { (json!(rt.failed), json!(rt.succeeded)) } else { (json!([]), json!([])) };
            outs.push(json!({"ret": ret, "log": log, "failed": failed, "succeeded": succeeded}));
        }
        json!(outs)
    });
}

/// py: web_steward.disk_watch, web_steward._DISK_WATCH
#[test]
fn disk_watch_vectors() {
    run_c8a("web_steward.disk_watch", |c| {
        let init = &c.args["init"];
        let mut dw = DiskWatch {
            day: init["day"].as_str().unwrap_or("").to_string(),
            notified: init["notified"].as_bool().unwrap_or(false),
        };
        let threshold: Option<f64> = c.opt("threshold");
        let ops: Vec<Value> = c.arg("ops");
        let mut outs = Vec::new();
        for op in &ops {
            let (rd, warn) = dw.decide(
                op["used"].as_i64().unwrap_or(0),
                op["free"].as_i64().unwrap_or(0),
                op["day"].as_str().unwrap_or(""),
                threshold.unwrap_or(DISK_WARN_PCT),
            );
            let mut log: Vec<Value> = Vec::new();
            if let Some(w) = warn {
                log.push(
                    json!(["diag", "disk_full_warning", {"path": op["path"], "pct": w.pct, "free_gb": w.free_gb}]),
                );
                let top: Vec<(i64, String)> = match &op["top"] {
                    Value::Array(a) => a
                        .iter()
                        .map(|x| (x[0].as_i64().unwrap_or(0), x[1].as_str().unwrap_or("").to_string()))
                        .collect(),
                    _ => Vec::new(),
                };
                log.push(json!(["notify", disk_notify_body(&w.head, &top), DISK_NOTIFY_TITLE]));
            }
            outs.push(json!({"ret": {"pct": rd.pct, "free_gb": rd.free_gb, "warned": rd.warned}, "log": log,
                             "state": {"day": dw.day, "notified": dw.notified}}));
        }
        json!(outs)
    });
}

/// py: web_steward._disk_notify
#[test]
fn disk_notify_vectors() {
    run_c8a("web_steward._disk_notify", |c| {
        let top: Vec<(i64, String)> = match &c.args["top"] {
            Value::Array(a) => {
                a.iter().map(|x| (x[0].as_i64().unwrap_or(0), x[1].as_str().unwrap_or("").to_string())).collect()
            }
            _ => Vec::new(),
        };
        json!({"body": disk_notify_body(&c.str("head"), &top), "title": DISK_NOTIFY_TITLE})
    });
}

/// py: web_steward.disk_top_dirs
#[test]
fn disk_top_dirs_vectors() {
    run_c8a("web_steward.disk_top_dirs", |c| {
        let roots = disk_roots("/home/x", 1000);
        let stdouts: Vec<Value> = c.arg("stdouts");
        let outputs: Vec<(String, Option<String>)> = roots
            .iter()
            .zip(&stdouts)
            .map(|(r, s)| (r.clone(), s.as_str().filter(|s| *s != "timeout").map(String::from)))
            .collect();
        match disk_top_dirs(&outputs, c.arg("n")) {
            Ok(top) => json!({"roots": roots, "top": top.iter().map(|(b, p)| json!([b, p])).collect::<Vec<_>>()}),
            Err(e) => {
                assert_eq!(e, DuError::NotDecimal);
                json!({"roots": null, "top": "raise"})
            }
        }
    });
}
