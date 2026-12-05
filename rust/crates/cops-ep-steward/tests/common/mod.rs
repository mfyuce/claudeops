//! B1 test ortamı (`cops-ep-state/tests/common`) + `web_steward.http_get` karşılaştırıcısı. Her şey geçici dizinde.
#![allow(dead_code)]
#[path = "../../../cops-ep-state/tests/common/mod.rs"]
mod base;
pub use base::{py_db, Env};
use cops_ep_state::pyjson;
use cops_ep_steward::Endpoint;
use cops_state::{Backend, Json};
use std::collections::BTreeMap;
use std::path::Path;

pub const BACKENDS: [Backend; 3] = [Backend::Files, Backend::Dual, Backend::Db];

pub fn mode(b: Backend) -> &'static str {
    match b {
        Backend::Files => "files",
        Backend::Dual => "dual",
        Backend::Db => "db",
    }
}

/// Boş DB şeması (dual/db) ya da hiçbir şey (files).
pub fn env(b: Backend) -> Env {
    let e = Env::new();
    if b != Backend::Files {
        py_db(&e, "");
    }
    e
}

pub fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let key = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if p.is_dir() && !p.is_symlink() {
                out.insert(key, b"<dizin>".to_vec());
                stack.push(p);
            } else {
                out.insert(key, std::fs::read(&p).unwrap_or_default());
            }
        }
    }
    out
}

/// Rust yanıtı (`None` = Python'a); dizine yazmadığı da denetlenir.
pub fn rust(e: &Env, b: Backend, ep: Endpoint, query: &str) -> Option<String> {
    let before = snapshot(&e.root);
    let r = ep.answer(&e.ro(b), query).map(|v| pyjson::dumps(&v));
    assert_eq!(snapshot(&e.root), before, "Rust okuması dizine yazdı");
    r
}

const PY: &str = "from urllib.parse import parse_qs
from claudeops.commands import web_steward as ws
for path, q in json.loads(sys.stdin.read()):
    print(json.dumps(ws.http_get(path, parse_qs(q))))";

pub fn python(e: &Env, b: Backend, ep: Endpoint, queries: &[&str]) -> Vec<String> {
    let cases = Json::Array(
        queries
            .iter()
            .map(|q| Json::Array(vec![Json::from(ep.path()), Json::from(*q)]))
            .collect(),
    );
    let (ok, out, err) = e.py_try(mode(b), PY, &cases.to_compact(), &[]);
    assert!(ok, "python hata:\n{err}");
    out.lines().map(str::to_string).collect()
}

/// Her sorgu için Rust cevap vermeli ve Python ile bayt bayt aynı olmalı. Dönüş: yanıtlar.
pub fn assert_same(e: &Env, b: Backend, ep: Endpoint, queries: &[&str]) -> Vec<String> {
    let r: Vec<_> = queries.iter().map(|q| rust(e, b, ep, q)).collect();
    let py = python(e, b, ep, queries);
    assert_eq!(py.len(), queries.len());
    for ((q, r), p) in queries.iter().zip(&r).zip(&py) {
        assert_eq!(r.as_deref(), Some(p.as_str()), "{b:?} {} ?{q}", ep.path());
    }
    py
}
