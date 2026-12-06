//! C7 dilim 5: `orphan_watch` yürütücüsü (Python `periodic.run_orphan_watch` + `orphan_watch.check/scan_*`). Tarama `cops-procscan`
//! (`scan_sockets/scan_procs/scan_cpu_hogs`, kendi paritesi var); burada: soket eylemleri (ölü soket dosyası silme, kendi `cops-usage-*`
//! sunucumuzu kapatma), anomali anahtarları, tek bildirim ve durum girdisi. Saf birleştirme [`assemble`] Python ile parite testli.
//! Hiçbir süreç ÖLDÜRÜLMEZ (yalnız kendi usage tmux sunucumuz `kill-server`).
use cops_procscan::leftovers::{
    scan_cpu_hogs, scan_procs, scan_sockets, CpuHog, CpuSample, CpuSamples, Leftover, ProcsInput,
    Server, SocketOrphan, HOG_PCT,
};
use cops_procscan::Config;
use cops_state::json::{Json, Map};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

pub const NAME: &str = "orphan_watch";

/// Dışarıya dokunan parçalar (testte sahte).
pub struct Deps<'a> {
    pub cfg: &'a Config,
    pub known_pids: &'a HashSet<u32>,
    pub panes: &'a HashSet<u32>,
    pub own_pid: u32,
    pub now: f64,
    pub sock_dir: PathBuf,
    pub probe: &'a mut dyn FnMut(&str) -> Server,
    /// `tmux -L ad kill-server` başarılı mı.
    pub kill_server: &'a mut dyn FnMut(&str) -> bool,
    /// (metin, başlık) -> gönderildi mi.
    pub notify: &'a mut dyn FnMut(&str, &str) -> bool,
}

#[derive(Debug, PartialEq)]
pub struct Res {
    pub ok: bool,
    pub msg: String,
    pub applied: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Scanned {
    pub deleted: Vec<String>,
    pub killed: Vec<String>,
    pub orphans: Vec<SocketOrphan>,
    pub procs: Vec<Leftover>,
}

/// `assemble` çıktısı: durum alanları + ileti + bildirim metni.
#[derive(Debug, PartialEq)]
pub struct Assembled {
    pub notified: Vec<String>,
    pub detail: Json,
    pub msg: String,
    pub notify_text: Option<String>,
}

fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}

/// Python `run_orphan_watch` gövdesinin saf kısmı (tarama sonuçlarından sonrası).
pub fn assemble(prev_notified: &[String], sc: &Scanned, hogs: &[CpuHog], now: f64) -> Assembled {
    let mut keys: Vec<String> = sc
        .orphans
        .iter()
        .map(|o| format!("sock:{}", o.name))
        .collect();
    keys.extend(sc.procs.iter().map(|p| format!("proc:{}", p.pid)));
    keys.extend(hogs.iter().map(|h| format!("cpu:{}", h.pid)));
    let prev: BTreeSet<&String> = prev_notified.iter().collect();
    let cur: BTreeSet<String> = keys.into_iter().collect();
    let new: Vec<&String> = cur.iter().filter(|k| !prev.contains(k)).collect();
    let obj = |p: Vec<(&str, Json)>| {
        Json::Object(
            p.into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect::<Map>(),
        )
    };
    let sockets = obj(vec![
        (
            "deleted",
            Json::Array(sc.deleted.iter().map(|x| s(x)).collect()),
        ),
        (
            "killed",
            Json::Array(sc.killed.iter().map(|x| s(x)).collect()),
        ),
        (
            "orphans",
            Json::Array(
                sc.orphans
                    .iter()
                    .map(|o| {
                        obj(vec![
                            ("name", s(&o.name)),
                            ("age_s", Json::Int(o.age_s)),
                            ("owner_pid", Json::Int(i64::from(o.owner_pid))),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]);
    let procs = Json::Array(
        sc.procs
            .iter()
            .map(|p| {
                obj(vec![
                    ("pid", Json::Int(i64::from(p.pid))),
                    ("name", s(&p.name)),
                    ("age_s", Json::Int(p.age_s)),
                    ("cwd", s(&p.cwd)),
                ])
            })
            .collect(),
    );
    let hog_json = Json::Array(
        hogs.iter()
            .map(|h| {
                obj(vec![
                    ("pid", Json::Int(i64::from(h.pid))),
                    ("name", s(&h.name)),
                    ("cmd", s(&h.cmd)),
                    ("pct", Json::Int(h.pct)),
                    ("span_s", Json::Int(h.span_s)),
                ])
            })
            .collect(),
    );
    let detail = obj(vec![
        ("sockets", sockets),
        ("procs", procs),
        ("hogs", hog_json),
        ("at", Json::Float(now)),
    ]);
    let notify_text = (!new.is_empty()).then(|| {
        let head: Vec<&str> = new.iter().take(6).map(|k| k.as_str()).collect();
        let mut t = format!("sahipsiz kaynak / CPU: {}", head.join(", "));
        if new.len() > 6 {
            t.push_str(&format!(" (+{})", new.len() - 6));
        }
        t
    });
    let mut msg = format!(
        "{} sahipsiz sunucu, {} sahipsiz CLI süreci; {} ölü soket silindi, {} usage sunucusu kapatıldı",
        sc.orphans.len(),
        sc.procs.len(),
        sc.deleted.len(),
        sc.killed.len()
    );
    if !hogs.is_empty() {
        let top: Vec<String> = hogs
            .iter()
            .take(3)
            .map(|h| format!("{}#{} %{}", h.name, h.pid, h.pct))
            .collect();
        msg.push_str(&format!("; CPU>%{}: {}", HOG_PCT as i64, top.join(", ")));
    }
    Assembled {
        notified: cur.into_iter().collect(),
        detail,
        msg,
        notify_text,
    }
}

fn samples_from(v: Option<&Json>) -> CpuSamples {
    let mut out = CpuSamples::new();
    if let Some(Json::Object(m)) = v {
        for (k, e) in m {
            let (Ok(pid), Json::Array(a)) = (k.parse::<u32>(), e) else {
                continue;
            };
            if let [a, b, c] = a.as_slice() {
                if let (Some(x), Some(y), Some(z)) = (a.as_f64(), b.as_f64(), c.as_f64()) {
                    out.insert(pid, CpuSample(x, y, z));
                }
            }
        }
    }
    out
}

fn samples_to(m: &CpuSamples) -> Json {
    Json::Object(
        m.iter()
            .map(|(pid, c)| {
                (
                    pid.to_string(),
                    Json::Array(vec![Json::Float(c.0), Json::Float(c.1), Json::Float(c.2)]),
                )
            })
            .collect(),
    )
}

fn strings(v: Option<&Json>) -> Vec<String> {
    match v {
        Some(Json::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// Soket taraması + eylemler (Python `scan_sockets`): ölü soket dosyası silinir, kendi usage sunucumuz kapatılıp silinir; kapatılamayan raporlanır.
type SockResult = (Vec<String>, Vec<String>, Vec<SocketOrphan>);

fn sockets(d: &mut Deps) -> Result<SockResult, String> {
    let rep =
        scan_sockets(d.cfg, &d.sock_dir, d.now, d.probe).map_err(|e| format!("{:?}", e.kind()))?;
    let (mut deleted, mut killed) = (Vec::new(), Vec::new());
    let mut orphans = rep.orphans;
    for name in rep.would_delete {
        if std::fs::remove_file(d.sock_dir.join(&name)).is_ok() {
            deleted.push(name);
        }
    }
    for o in rep.would_kill {
        if (d.kill_server)(&o.name) && std::fs::remove_file(d.sock_dir.join(&o.name)).is_ok() {
            killed.push(o.name);
        } else {
            orphans.push(o);
        }
    }
    deleted.sort();
    killed.sort();
    orphans.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((deleted, killed, orphans))
}

/// Tek koşu. `st` bu işin durum girdisidir (`cpu_prev`, `notified`, `detail` güncellenir). `apply=false`: yalnız plan.
pub fn run(d: &mut Deps, st: &mut Map, apply: bool) -> Res {
    if !apply {
        return Res {
            ok: true,
            msg: "plan: yardımcı tmux soketleri ve tanınmayan yaşlı CLI süreçleri taranır (hiçbir süreç öldürülmez)".into(),
            applied: false,
        };
    }
    let (deleted, killed, orphans) = match sockets(d) {
        Ok(x) => x,
        Err(e) => {
            return Res {
                ok: false,
                msg: format!("tarama hatası: {e}"),
                applied: true,
            }
        }
    };
    let procs = match scan_procs(
        d.cfg,
        &ProcsInput {
            known: d.known_pids,
            panes: d.panes,
            own_pid: d.own_pid,
            now: d.now,
        },
    ) {
        Ok(r) => r.procs,
        Err(e) => {
            return Res {
                ok: false,
                msg: format!("tarama hatası: {:?}", e.kind()),
                applied: true,
            }
        }
    };
    let prev = samples_from(st.get("cpu_prev"));
    let hogs = match scan_cpu_hogs(d.cfg, &prev, d.own_pid, d.now, HOG_PCT) {
        Ok(r) => {
            st.insert("cpu_prev".into(), samples_to(&r.samples));
            r.hogs
        }
        Err(_) => Vec::new(), // eski örnek tablosu korunur
    };
    let sc = Scanned {
        deleted,
        killed,
        orphans,
        procs,
    };
    let a = assemble(&strings(st.get("notified")), &sc, &hogs, d.now);
    st.insert(
        "notified".into(),
        Json::Array(a.notified.iter().map(|x| s(x)).collect()),
    );
    st.insert("detail".into(), a.detail.clone());
    if let Some(t) = &a.notify_text {
        let _ = (d.notify)(t, "claudeops sahipsiz");
    }
    Res {
        ok: true,
        msg: a.msg,
        applied: true,
    }
}

pub fn sock_dir_default(uid: u32) -> PathBuf {
    cops_procscan::leftovers::default_sock_dir(uid)
}

/// `tmux -L ad kill-server` (TMUX_TMPDIR = soket dizininin üstü; Python ile aynı).
pub fn kill_server_cmd(sock_dir: &Path, name: &str) -> bool {
    let mut c = std::process::Command::new("tmux");
    c.args(["-L", name, "kill-server"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(p) = sock_dir.parent() {
        c.env("TMUX_TMPDIR", p);
    }
    c.status().is_ok_and(|s| s.success())
}
