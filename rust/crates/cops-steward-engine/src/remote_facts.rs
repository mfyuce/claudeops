//! C8d dilim 51: uzak `session_facts` zenginleştirmesi. Python `web_steward._probe_facts` / `_apply_facts` / `_remote_waiting` /
//! `_remote_born` / `_remote_last_assistant` ve `_remote_views`in zenginleştirme gövdesi. Saf kararlar + [`RemoteIo`] arkasında G/Ç
//! (`get_raw("/api/session/facts")`, `get_raw("/api/term/chat")`); ağ YOK, anahtar KAPALI, rota/tick bağı YOK (gölge tick bunu
//! çağırmaz: `remote::remote_views` zenginleştirmesiz kalır).
//!
//! | py | Rust |
//! |---|---|
//! | `_CAPS` + `_caps_put/_caps_cached` | [`CapsCache`] (süreç belleği: çağıran TEK örnek tutar) |
//! | `_probe_facts`, `host_capabilities` | [`probe_facts`], [`host_capabilities`] |
//! | `_apply_facts` | [`apply_facts`] |
//! | `_remote_waiting` | [`remote_waiting`] |
//! | `_remote_born` | [`remote_born`] |
//! | `_remote_last_assistant` | [`remote_last_assistant`] |
//! | `_remote_views` (satır seçimi + zenginleştirme) | [`remote_views_enriched`] |
//!
//! Bilinçli farklar (hepsi "Python'un eşzamanlı iş parçacıkları" ile "tek iş parçacıklı port" arasında):
//! * Python `_remote_views`/`_remote_last_assistant` her host/oturum için AYRI iş parçacığı açıp `join(deadline)` eder. Port sıralı
//!   çalışır; "süresi dolan iş parçacığı" kararı `mono()` ölçümüyle verilir: bir okuma `took > bütçe` sürdüyse sonucu ATILIR ve host
//!   `failed` olur (Python: deadline'da hâlâ canlı iş parçacığı); her okuma kendi süresiyle ölçülür, TÜM okumalar yapılır (Python'da
//!   hepsi eşzamanlı başlardı). Sıralı koşunun duvar süresi okumaların TOPLAMIdır: gerçek bağda (copsd) host/oturum başına okumayı
//!   paralel koşmak çağıranın işidir, ilkel işlevler ([`probe_facts`], [`last_assistant_one`]) tek host/oturumluktur.
//! * Python'un `_remote.get` istisnası (`except Exception`) burada yok: [`RemoteIo::get_raw`] istisna vermez, ağ hatası
//!   `({ok:false,error:"<host> unreachable: ..."}, 0)` döner (taşıma hatası sayılır, Python istisna kolunun aynı sonucu).
//! * `int(tok)` çok büyük (> i64) kayan sayılarda Python keyfi büyük tamsayı üretir, burada doyar (gerçek bağlam sayacı bu ölçekte yok).
use crate::remote::{remote_selected, remote_view};
use crate::remotesess::{is_transport_error, GetReq, RemoteIo};
use cops_steward_core::identity::normalize_host;
use cops_steward_core::pyc::{round_to, str_of, truthy};
use cops_steward_core::types::{SessionView, World};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type Doc = Map<String, Value>;

/// py `REMOTE_CAPS_RECHECK_SECONDS`.
pub const REMOTE_CAPS_RECHECK_SECONDS: f64 = 600.0;
/// py `REMOTE_READ_BUDGET_SECONDS` (tick başına uzak okumaların TOPLAM süresi).
pub const REMOTE_READ_BUDGET_SECONDS: f64 =
    cops_steward_core::hosthealth::REMOTE_READ_BUDGET_SECONDS;
/// py `_remote_born` içindeki `_probe_facts(host, [name], 5.0)`.
pub const BORN_PROBE_BUDGET_SECONDS: f64 = 5.0;

/// py `{"api": int, "capabilities": [str]}`. `api` 0 = eski host (`/api/session/facts` 404) ya da bilinmiyor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps {
    pub api: i128,
    pub capabilities: Vec<String>,
}

impl Caps {
    /// py `{"api": 0, "capabilities": []}`.
    pub fn unknown() -> Caps {
        Caps {
            api: 0,
            capabilities: Vec::new(),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.capabilities.iter().any(|c| c == name)
    }
}

/// py `_CAPS`: host -> (yoklama zamanı, yetenek).
#[derive(Debug, Default)]
pub struct CapsCache {
    map: HashMap<String, (f64, Caps)>,
}

impl CapsCache {
    pub fn new() -> CapsCache {
        CapsCache::default()
    }

    /// py `_caps_put`: yetenek listesi uzak alandır (güvenilmez): liste değilse boş, yalnız dize öğeler.
    fn put(&mut self, host: &str, api: i128, capabilities: Option<&Value>, now: f64) -> Caps {
        let capabilities: Vec<String> = match capabilities {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        let caps = Caps { api, capabilities };
        self.map.insert(host.to_string(), (now, caps.clone()));
        caps
    }

    /// py `_caps_cached`: önbellekteki yetenek ya da `None` (hiç yok / `api` 0 kaydı 10 dk'dan eski: yeniden yoklanmalı).
    pub fn cached(&self, host: &str, now: f64) -> Option<Caps> {
        let (at, caps) = self.map.get(host)?;
        if caps.api == 0 && now - at >= REMOTE_CAPS_RECHECK_SECONDS {
            return None;
        }
        Some(caps.clone())
    }
}

/// py `isinstance(x, (int, float)) and not isinstance(x, bool)` (JSON: Number).
fn num(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        _ => None,
    }
}

/// py `isinstance(parsed.get("api"), int) and not bool` (JSON tamsayı).
fn int_api(v: Option<&Value>) -> Option<i128> {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from)),
        _ => None,
    }
}

/// py `_probe_facts(host, names, budget, now, failed)`: `GET /api/session/facts` -> (yetenek, {ad: olgular}). Tek istek hem yetenek
/// yoklaması hem veri okumasıdır. 404 = eski host: önbelleğe api 0 yazılır, taşıma hatası SAYILMAZ. Ağ/zaman aşımı/başka HTTP hatası:
/// önbelleğe YAZILMAZ, yetenek önbellekteki (yoksa api 0) döner ve olgu boştur. Önbellekte taze api 0 kaydı varsa HİÇ istek atılmaz.
pub fn probe_facts(
    io: &mut dyn RemoteIo,
    cache: &mut CapsCache,
    host: &str,
    names: &[String],
    budget: f64,
    now: f64,
    failed: Option<&mut BTreeSet<String>>,
) -> (Caps, Doc) {
    let cached = cache.cached(host, now);
    if let Some(c) = cached.as_ref().filter(|c| c.api == 0) {
        return (c.clone(), Doc::new());
    }
    let (parsed, status) = io.get_raw(
        host,
        "/api/session/facts",
        &json!({"names": names.join(",")}),
        budget,
    );
    probe_finish(cache, host, parsed, status, now, cached, failed)
}

/// [`probe_facts`] ikinci yarı: yanıtı işler (önbellek yazımı, taşıma hatası kaydı). Paralel yol ([`probe_facts_many`]) aynı kararı verir.
fn probe_finish(
    cache: &mut CapsCache,
    host: &str,
    parsed: Value,
    status: u16,
    now: f64,
    cached: Option<Caps>,
    failed: Option<&mut BTreeSet<String>>,
) -> (Caps, Doc) {
    if let Some(f) = failed {
        if is_transport_error(host, &parsed, status) {
            f.insert(host.to_string());
        }
    }
    if status == 404 {
        return (cache.put(host, 0, None, now), Doc::new());
    }
    if status == 200 && parsed.is_object() && parsed.get("ok") != Some(&Value::Bool(false)) {
        if let Some(api) = int_api(parsed.get("api")) {
            let caps = cache.put(host, api, parsed.get("capabilities"), now);
            let sess = match parsed.get("sessions") {
                Some(Value::Object(m)) => m.clone(),
                _ => Doc::new(),
            };
            return (caps, sess);
        }
    }
    (cached.unwrap_or_else(Caps::unknown), Doc::new())
}

/// Birden çok host için [`probe_facts`]: istekler en çok `max_par` eşzamanlı ([`RemoteIo::get_many`]); önbellekte taze api 0 olan host'a
/// istek atılmaz. Sonuç girdi sırasında `(caps, olgular, geçen_saniye)` (istek atılmayanda süre 0).
pub fn probe_facts_many(
    io: &mut dyn RemoteIo,
    cache: &mut CapsCache,
    targets: &[(String, Vec<String>)],
    budget: f64,
    now: f64,
    max_par: usize,
    mut failed: Option<&mut BTreeSet<String>>,
) -> Vec<(Caps, Doc, f64)> {
    let mut slot: Vec<Option<(Caps, Doc, f64)>> = vec![None; targets.len()];
    let mut reqs = Vec::new();
    let mut idx = Vec::new();
    for (i, (host, names)) in targets.iter().enumerate() {
        if let Some(c) = cache.cached(host, now).filter(|c| c.api == 0) {
            slot[i] = Some((c, Doc::new(), 0.0));
            continue;
        }
        reqs.push(GetReq {
            host: host.clone(),
            path: "/api/session/facts".into(),
            params: json!({"names": names.join(",")}),
            timeout: budget,
        });
        idx.push(i);
    }
    for (k, (parsed, status, took)) in io.get_many(&reqs, max_par).into_iter().enumerate() {
        let i = idx[k];
        let host = &targets[i].0;
        let cached = cache.cached(host, now);
        let (c, d) = probe_finish(
            cache,
            host,
            parsed,
            status,
            now,
            cached,
            failed.as_deref_mut(),
        );
        slot[i] = Some((c, d, took));
    }
    slot.into_iter().map(|o| o.expect("slot")).collect()
}

/// py `host_capabilities(host, now, budget)`: önbellekten, yoksa (ya da api 0 kaydı 10 dk'dan eskiyse) ad listesiz facts yoklamasıyla.
pub fn host_capabilities(
    io: &mut dyn RemoteIo,
    cache: &mut CapsCache,
    host: &str,
    now: f64,
    budget: f64,
) -> Caps {
    if let Some(c) = cache.cached(host, now) {
        return c;
    }
    probe_facts(io, cache, host, &[], budget, now, None).0
}

/// py `_apply_facts(v, f, now, row_history)`: uzak olguları görünüme işler (başlangıç yaş saniyesinden, alt ajan gerçek değer, bağlam, son
/// asistan metni). `row_history`: durum satırının `history_size` değeri (yalnız tamsayı; Python herhangi bir değeri taşırdı).
pub fn apply_facts(v: &mut SessionView, f: &Doc, now: f64, row_history: Option<i64>) {
    if let Some(age) = num(f.get("started_age_s")).filter(|a| *a >= 0.0) {
        v.started_at = now - age;
    }
    v.subagent_active = f.get("subagent_active") == Some(&Value::Bool(true));
    v.subagent_unknown = false;
    v.question_open = f.get("question_open") == Some(&Value::Bool(true));
    if let Some(oage) = num(f.get("owner_input_age_s")).filter(|a| *a >= 0.0) {
        v.owner_input_at = now - oage;
    }
    if let Some(Value::String(waiting)) = f.get("waiting_for") {
        v.waiting_for = waiting.clone();
        v.waiting_since = match num(f.get("waiting_age_s")) {
            Some(w) if !waiting.is_empty() && w >= 0.0 => now - w,
            _ => 0.0,
        };
    }
    if let Some(tok) = num(f.get("context_tokens")).filter(|t| *t > 0.0) {
        v.context_tokens = Some(tok as i64);
        if v.history_size.is_none() {
            v.history_size = row_history;
        }
    }
    v.last_assistant = match f.get("last_assistant") {
        Some(x) if truthy(x) => str_of(x),
        _ => String::new(),
    };
}

/// py `_remote_waiting(row, facts)`: facts bildiriyorsa onun `waiting_for`u, değilse (okunamadı / eski host) durum satırındaki alan.
pub fn remote_waiting(row: &Doc, facts: Option<&Value>) -> String {
    if let Some(Value::String(s)) = facts.and_then(|f| f.get("waiting_for")) {
        return s.clone();
    }
    match row.get("waiting_for") {
        Some(x) if truthy(x) => str_of(x),
        _ => String::new(),
    }
}

/// py `_remote_born(host, name, rt)`: `now - facts.started_age_s` (yaş, saat kayması yok), 2 hane yuvarlanmış. Bilinmiyorsa (eski host
/// 404, olgu yok, ağ hatası, devre açık) 0. `now` = `time.time()` (gerçek duvar saati); devre kesici `io.blocked(host)`.
pub fn remote_born(
    io: &mut dyn RemoteIo,
    cache: &mut CapsCache,
    host: &str,
    name: &str,
    now: f64,
) -> f64 {
    if io.blocked(host) {
        return 0.0;
    }
    let (_caps, facts) = probe_facts(
        io,
        cache,
        host,
        &[name.to_string()],
        BORN_PROBE_BUDGET_SECONDS,
        now,
        None,
    );
    let age = match facts.get(name) {
        Some(Value::Object(f)) => num(f.get("started_age_s")),
        _ => None,
    };
    match age {
        Some(a) if a >= 0.0 => round_to(now - a, 2),
        _ => 0.0,
    }
}

/// Tek okumanın sonucu ([`last_assistant_one`]). Python iki bağımsız karar verir: taşıma hatası (host suçlama) ve metin (`ok` ve
/// `supported`); ikisi birlikte olabilir (HTTP 502-504 + `ok`/`supported` gövde).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRead {
    /// `_is_transport_error`: host `bad`, değilse `good`.
    pub transport: bool,
    /// `ok` ve `supported`: `str(assistant or "")`.
    pub text: Option<String>,
}

/// py `_remote_last_assistant` içindeki tek `work(host, name)`: `GET /api/term/chat?mode=last`.
pub fn last_assistant_one(io: &mut dyn RemoteIo, host: &str, name: &str, budget: f64) -> ChatRead {
    let (parsed, status) = io.get_raw(
        host,
        "/api/term/chat",
        &json!({"name": name, "mode": "last"}),
        budget,
    );
    chat_read(host, &parsed, status)
}

fn chat_read(host: &str, parsed: &Value, status: u16) -> ChatRead {
    let transport = is_transport_error(host, parsed, status);
    let text = (parsed.is_object()
        && parsed.get("ok").is_some_and(truthy)
        && parsed.get("supported").is_some_and(truthy))
    .then(|| match parsed.get("assistant") {
        Some(x) if truthy(x) => str_of(x),
        _ => String::new(),
    });
    ChatRead { transport, text }
}

/// [`remote_last_assistant`]in paralel biçimi: okumalar en çok `max_par` eşzamanlı; her okuma KENDİ süresiyle ölçülür (`took > bütçe` =
/// deadline'da canlı iş parçacığı: sonuç atılır, host suçlanır). Karar kuralı sıralı sürümle aynı.
pub fn remote_last_assistant_many(
    io: &mut dyn RemoteIo,
    targets: &[(String, String)],
    budget: f64,
    max_par: usize,
    failed: &mut BTreeSet<String>,
    ok: &mut BTreeSet<String>,
) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    if targets.is_empty() {
        return out;
    }
    let reqs: Vec<GetReq> = targets
        .iter()
        .map(|(h, n)| GetReq {
            host: h.clone(),
            path: "/api/term/chat".into(),
            params: json!({"name": n, "mode": "last"}),
            timeout: budget,
        })
        .collect();
    let mut bad: BTreeSet<String> = BTreeSet::new();
    let mut good: BTreeSet<String> = BTreeSet::new();
    for ((host, name), (parsed, status, took)) in targets.iter().zip(io.get_many(&reqs, max_par)) {
        if took > budget {
            bad.insert(host.clone());
            continue;
        }
        let r = chat_read(host, &parsed, status);
        if r.transport {
            bad.insert(host.clone());
        } else {
            good.insert(host.clone());
        }
        if let Some(t) = r.text {
            out.insert((host.clone(), name.clone()), t);
        }
    }
    failed.extend(bad.difference(&good).cloned());
    ok.extend(good);
    out
}

/// py `_remote_last_assistant(targets, budget, failed)`: {(host, ad): son asistan metni}. Süresi dolan ya da hata veren okuma sonuçta
/// YOK (= "" bilinmiyor). `failed`: taşıma hatası/zaman aşımı alan host'lar (en az bir okuması TEMİZ dönen host suçlanmaz: yavaş olan
/// TEK oturumdur); `ok`: en az bir okuması temiz dönenler. `mono` = `time.monotonic()`. Sıralı port notu için modül belgesine bak.
pub fn remote_last_assistant(
    io: &mut dyn RemoteIo,
    targets: &[(String, String)],
    budget: f64,
    failed: &mut BTreeSet<String>,
    ok: &mut BTreeSet<String>,
    mono: &mut dyn FnMut() -> f64,
) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    if targets.is_empty() {
        return out;
    }
    let mut bad: BTreeSet<String> = BTreeSet::new();
    let mut good: BTreeSet<String> = BTreeSet::new();
    for (host, name) in targets {
        let start = mono();
        let r = last_assistant_one(io, host, name, budget);
        if mono() - start > budget {
            bad.insert(host.clone()); // deadline'da hâlâ canlı iş parçacığı: sonuç atılır
            continue;
        }
        if r.transport {
            bad.insert(host.clone());
        } else {
            good.insert(host.clone());
        }
        if let Some(t) = r.text {
            out.insert((host.clone(), name.clone()), t);
        }
    }
    failed.extend(bad.difference(&good).cloned());
    ok.extend(good);
    out
}

/// [`remote_views_enriched`] çıktısı.
#[derive(Debug, Clone)]
pub struct EnrichedViews {
    pub views: Vec<SessionView>,
    /// py `rt.failed |= read_failed`: facts/term-chat okumasında taşıma hatası ya da zaman aşımı alan host'lar (devre kesiciyi besler).
    pub read_failed: BTreeSet<String>,
    /// py `rt.read_ok`: okuması temiz dönen host'lar (devre kesicinin "art arda" sayacını sıfırlar).
    pub read_ok: BTreeSet<String>,
}

/// py `_remote_views(world, now, rt)` (zenginleştirmeli tam görünüm): `rows` = taze host satırları (her satır `host` taşır; Python
/// `dict(r, host=h)`); `fresh` = tick anlık görüntüsündeki taze host'lar. Satır seçimi `select_rows`, görünüm `remote_view`; sonra host başına
/// TEK facts isteği (started/subagent/bağlam/son asistan), bildirmeyen (eski) host ve olgusu gelmeyen oturum için `term/chat` yolu.
/// Tüm okumalar TOPLAM `read_budget` (= [`REMOTE_READ_BUDGET_SECONDS`]) içinde. `max_par` > 1: host/oturum okumaları en çok bu kadar
/// eşzamanlı ([`RemoteIo::get_many`], python'daki iş parçacığı başına okumanın SINIRLI karşılığı); 0/1 = sıralı.
#[allow(clippy::too_many_arguments)]
pub fn remote_views_enriched(
    io: &mut dyn RemoteIo,
    cache: &mut CapsCache,
    rows: &[Doc],
    world: &World,
    fresh: &BTreeSet<String>,
    now: f64,
    read_budget: f64,
    max_par: usize,
    mono: &mut dyn FnMut() -> f64,
) -> EnrichedViews {
    let mut read_failed: BTreeSet<String> = BTreeSet::new();
    let wanted: BTreeSet<String> = world.hosts.values().cloned().collect();
    if wanted.is_empty() {
        return EnrichedViews {
            views: Vec::new(),
            read_failed,
            read_ok: BTreeSet::new(),
        };
    }
    let fresh: BTreeSet<String> = fresh.intersection(&wanted).cloned().collect();
    // py: `for h in sorted(set(world.hosts.values()))`: satırlar host adına göre sıralı (host içinde satır sırası korunur)
    let ordered: Vec<Doc> = wanted
        .iter()
        .flat_map(|h| {
            rows.iter()
                .filter(move |r| normalize_host(r.get("host").unwrap_or(&Value::Null)) == *h)
                .cloned()
        })
        .collect();
    let selected = remote_selected(&ordered, world, &fresh);
    let mut views: Vec<SessionView> = selected
        .iter()
        .map(|r| {
            remote_view(
                r,
                r.get("host").and_then(Value::as_str).unwrap_or(""),
                now,
                world,
            )
        })
        .collect();
    // py `{(host, ad): r.get("history_size")}` (aynı anahtarda sonuncu geçer)
    let mut history: HashMap<(String, String), Option<i64>> = HashMap::new();
    for r in &selected {
        let host = r.get("host").and_then(Value::as_str).unwrap_or("");
        let name = r
            .get("name")
            .map(|n| if truthy(n) { str_of(n) } else { String::new() })
            .unwrap_or_default();
        history.insert(
            (host.to_string(), name),
            r.get("history_size").and_then(Value::as_i64),
        );
    }
    let deadline = mono() + read_budget;
    // çalışan görünümler host'a göre (ilk görülme sırası)
    let mut hosts_order: Vec<String> = Vec::new();
    let mut running: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, v) in views.iter().enumerate() {
        if v.running {
            if !running.contains_key(&v.host) {
                hosts_order.push(v.host.clone());
            }
            running.entry(v.host.clone()).or_default().push(i);
        }
    }
    // facts yoklaması (host başına tek istek)
    let t_probe = mono();
    let probe_budget = (deadline - t_probe).max(0.5);
    let mut got: HashMap<String, Doc> = HashMap::new();
    if max_par > 1 {
        let targets: Vec<(String, Vec<String>)> = hosts_order
            .iter()
            .map(|h| {
                (
                    h.clone(),
                    running[h].iter().map(|&i| views[i].name.clone()).collect(),
                )
            })
            .collect();
        let res = probe_facts_many(
            io,
            cache,
            &targets,
            probe_budget,
            now,
            max_par,
            Some(&mut read_failed),
        );
        for ((h, _), (caps, facts, took)) in targets.iter().zip(res) {
            if took > deadline - t_probe {
                read_failed.insert(h.clone());
                continue;
            }
            if caps.has("session_facts") {
                got.insert(h.clone(), facts);
            }
        }
    } else {
        for h in &hosts_order {
            let names: Vec<String> = running[h].iter().map(|&i| views[i].name.clone()).collect();
            let start = mono();
            let (caps, facts) = probe_facts(
                io,
                cache,
                h,
                &names,
                probe_budget,
                now,
                Some(&mut read_failed),
            );
            if mono() - start > deadline - t_probe {
                read_failed.insert(h.clone()); // deadline'da hâlâ canlı iş parçacığı: olgular atılır
                continue;
            }
            if caps.has("session_facts") {
                got.insert(h.clone(), facts);
            }
        }
    }
    let mut fallback: Vec<(String, String)> = Vec::new();
    for v in views.iter_mut() {
        if !v.running {
            continue;
        }
        let f = got.get(&v.host).and_then(|m| m.get(&v.name));
        match f {
            Some(Value::Object(fm)) if fm.get("running") != Some(&Value::Bool(false)) => {
                let h = history
                    .get(&(v.host.clone(), v.name.clone()))
                    .copied()
                    .flatten();
                apply_facts(v, fm, now, h);
                if v.last_assistant.is_empty() {
                    // facts yanıtladı ama `last_assistant` BOŞ: olgular kalır, yalnız METİN term/chat'ten tamamlanır
                    fallback.push((v.host.clone(), v.name.clone()));
                }
            }
            _ => fallback.push((v.host.clone(), v.name.clone())),
        }
    }
    let left = deadline - mono();
    let mut text_failed: BTreeSet<String> = BTreeSet::new();
    let mut text_ok: BTreeSet<String> = BTreeSet::new();
    let texts = if !fallback.is_empty() && left > 0.0 {
        if max_par > 1 {
            remote_last_assistant_many(io, &fallback, left, max_par, &mut text_failed, &mut text_ok)
        } else {
            remote_last_assistant(io, &fallback, left, &mut text_failed, &mut text_ok, mono)
        }
    } else {
        BTreeMap::new()
    };
    // facts'i bu tick'te temiz dönen host ulaşılabilirdir: yavaş kalan TEK oturumun metni host'u düşürmesin (P1-01)
    read_failed.extend(
        text_failed
            .into_iter()
            .filter(|h| got.get(h).is_none_or(|f| f.is_empty())),
    );
    let read_ok: BTreeSet<String> = got
        .into_keys()
        .chain(text_ok)
        .filter(|h| !read_failed.contains(h))
        .collect();
    for v in views.iter_mut() {
        if let Some(t) = texts.get(&(v.host.clone(), v.name.clone())) {
            if !t.is_empty() {
                v.last_assistant = t.clone();
            }
        }
    }
    EnrichedViews {
        views,
        read_failed,
        read_ok,
    }
}

/// Gölge tick için zenginleştirici ([`crate::shadow::Sources::remote_enriched`] gövdesi): uzak G/Ç + yetenek önbelleği + paralellik üst sınırı.
/// `read_failed`/`read_ok` (devre kesiciyi besleyen py `rt.failed`/`rt.read_ok`) gölgede YAZILMAZ; son turun kümeleri
/// [`RemoteEnricher::last_failed`] ve [`RemoteEnricher::last_ok`]ta kalır (canlı bağ: `cops_hosts::health::TickState`).
pub struct RemoteEnricher {
    io: Box<dyn RemoteIo>,
    cache: CapsCache,
    max_par: usize,
    budget: f64,
    started: std::time::Instant,
    pub last_failed: BTreeSet<String>,
    pub last_ok: BTreeSet<String>,
}

impl RemoteEnricher {
    pub fn new(io: Box<dyn RemoteIo>, max_par: usize, budget: f64) -> RemoteEnricher {
        RemoteEnricher {
            io,
            cache: CapsCache::new(),
            max_par,
            budget,
            started: std::time::Instant::now(),
            last_failed: BTreeSet::new(),
            last_ok: BTreeSet::new(),
        }
    }

    pub fn views(
        &mut self,
        rows: &[Doc],
        world: &World,
        fresh: &BTreeSet<String>,
        now: f64,
    ) -> Vec<SessionView> {
        let t0 = self.started;
        let mut mono = move || t0.elapsed().as_secs_f64();
        let r = remote_views_enriched(
            self.io.as_mut(),
            &mut self.cache,
            rows,
            world,
            fresh,
            now,
            self.budget,
            self.max_par,
            &mut mono,
        );
        self.last_failed = r.read_failed;
        self.last_ok = r.read_ok;
        r.views
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        gets: Vec<(String, String, Value)>,
        reply: (Value, u16),
    }

    impl RemoteIo for Fake {
        fn rows(&mut self, _host: &str) -> Option<Vec<Doc>> {
            None
        }
        fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
            (Value::Null, 0)
        }
        fn get_raw(&mut self, host: &str, path: &str, params: &Value, _t: f64) -> (Value, u16) {
            self.gets
                .push((host.to_string(), path.to_string(), params.clone()));
            self.reply.clone()
        }
    }

    #[test]
    fn probe_caches_api_zero_and_skips_request() {
        let mut io = Fake {
            gets: vec![],
            reply: (json!({}), 404),
        };
        let mut c = CapsCache::new();
        let (caps, f) = probe_facts(&mut io, &mut c, "h", &["a".into()], 5.0, 100.0, None);
        assert_eq!(caps, Caps::unknown());
        assert!(f.is_empty());
        assert_eq!(io.gets.len(), 1);
        probe_facts(&mut io, &mut c, "h", &["a".into()], 5.0, 200.0, None);
        assert_eq!(io.gets.len(), 1, "taze api 0: istek yok");
        probe_facts(
            &mut io,
            &mut c,
            "h",
            &["a".into()],
            5.0,
            100.0 + 600.0,
            None,
        );
        assert_eq!(io.gets.len(), 2, "10 dk sonra yeniden yoklanır");
    }

    #[test]
    fn born_rounds_half_even_like_python() {
        let mut io = Fake {
            gets: vec![],
            reply: (
                json!({"ok": true, "api": 2, "capabilities": ["session_facts"], "sessions": {"x": {"started_age_s": 0.0}}}),
                200,
            ),
        };
        let mut c = CapsCache::new();
        // 1700000000.125 ikilik tabanda tam: Python round(.., 2) = 1700000000.12
        assert_eq!(
            remote_born(&mut io, &mut c, "h", "x", 1_700_000_000.125),
            1_700_000_000.12
        );
    }
}

#[cfg(test)]
mod par_tests {
    use super::*;
    use std::cell::RefCell;

    /// `get_many` çağrılarını ve tek tek `get_raw`ı sayar; yanıt host'a göre.
    struct Par {
        many: RefCell<Vec<usize>>,
        single: usize,
        slow: Option<&'static str>,
    }
    impl RemoteIo for Par {
        fn rows(&mut self, _: &str) -> Option<Vec<Doc>> {
            None
        }
        fn post_raw(&mut self, _: &str, _: &str, _: &Value, _: f64) -> (Value, u16) {
            (Value::Null, 0)
        }
        fn get_raw(&mut self, _: &str, _: &str, _: &Value, _: f64) -> (Value, u16) {
            self.single += 1;
            (Value::Null, 0)
        }
        fn get_many(&mut self, reqs: &[GetReq], max_par: usize) -> Vec<(Value, u16, f64)> {
            self.many.borrow_mut().push(max_par);
            reqs.iter()
                .map(|r| {
                    let took = if Some(r.host.as_str()) == self.slow { 99.0 } else { 0.1 };
                    if r.path == "/api/session/facts" {
                        (
                            json!({"ok": true, "api": 2, "capabilities": ["session_facts"], "sessions": {}}),
                            200,
                            took,
                        )
                    } else {
                        (json!({"ok": true, "supported": true, "assistant": format!("hi {}", r.host)}), 200, took)
                    }
                })
                .collect()
        }
    }

    #[test]
    fn many_probe_uses_get_many_and_skips_cached_zero() {
        let mut io = Par {
            many: RefCell::new(vec![]),
            single: 0,
            slow: None,
        };
        let mut c = CapsCache::new();
        c.put("old", 0, None, 100.0);
        let t = vec![
            ("a".to_string(), vec!["x".to_string()]),
            ("old".to_string(), vec![]),
        ];
        let r = probe_facts_many(&mut io, &mut c, &t, 5.0, 100.0, 4, None);
        assert_eq!(io.single, 0);
        assert_eq!(*io.many.borrow(), vec![4]);
        assert!(r[0].0.has("session_facts"));
        assert_eq!(r[1].0.api, 0);
        assert_eq!(r[1].2, 0.0);
    }

    #[test]
    fn many_chat_reads_discard_slow_and_blame_only_bad_hosts() {
        let mut io = Par {
            many: RefCell::new(vec![]),
            single: 0,
            slow: Some("h2"),
        };
        let t = vec![
            ("h1".to_string(), "a".to_string()),
            ("h2".to_string(), "b".to_string()),
        ];
        let mut failed = BTreeSet::new();
        let mut ok = BTreeSet::new();
        let out = remote_last_assistant_many(&mut io, &t, 5.0, 2, &mut failed, &mut ok);
        assert_eq!(
            out.get(&("h1".into(), "a".into())).map(String::as_str),
            Some("hi h1")
        );
        assert!(!out.contains_key(&("h2".into(), "b".into())));
        assert_eq!(failed, BTreeSet::from(["h2".to_string()]));
        assert_eq!(ok, BTreeSet::from(["h1".to_string()]));
        assert_eq!(io.single, 0);
    }

    #[test]
    fn enricher_reads_facts_in_parallel_and_applies_them() {
        let mut world = World::default();
        world.hosts.insert("proj".into(), "h1".into());
        world.owners.insert("proj".into(), "default".into()); // satır ancak kayıtlı projeye eşlenirse seçilir
        let row = |name: &str| {
            let mut d = Doc::new();
            d.insert("name".into(), json!(name));
            d.insert("host".into(), json!("h1"));
            d.insert("running".into(), json!(true));
            d.insert("cli".into(), json!("claude"));
            d
        };
        let rows = vec![row("proj")];
        let fresh = BTreeSet::from(["h1".to_string()]);
        let io = Par {
            many: RefCell::new(vec![]),
            single: 0,
            slow: None,
        };
        let mut e = RemoteEnricher::new(Box::new(io), 4, 10.0);
        let v = e.views(&rows, &world, &fresh, 1000.0);
        assert!(e.last_failed.is_empty());
        assert_eq!(e.last_ok, fresh);
        assert_eq!(v.len(), 1);
        for x in &v {
            assert_eq!(x.host, "h1");
        }
    }
}
