//! C8d G8b: `brainopts::brain_ucli_opts` Python `web_steward._brain_ucli_opts` ile aynı `(opts, model, err)` ve aynı dış dünya çağrı
//! günlüğü (`parity/brainopts_golden.py` -> `fixtures/brainopts_golden.json`, GERÇEK Python işlevi; dış dünya yamalı).
use cops_steward_core::pyc;
use cops_steward_engine::brainopts::{
    brain_ucli_opts, BrainOptsCfg, BrainOptsPorts, BrainRaw, UcliService,
};
use serde_json::{Map, Value};
use std::cell::RefCell;

#[derive(Default)]
struct Calls {
    raw: Option<(String, Option<f64>, Vec<String>)>,
    validate_n: usize,
    services_called: bool,
    default_called: bool,
    instr_ws: Option<String>,
    log: Vec<(String, String, String, String)>,
}

struct Fake<'a> {
    c: &'a Value,
    calls: RefCell<Calls>,
}

impl BrainOptsPorts for Fake<'_> {
    fn validate_cli_opts(&self, raw: &BrainRaw) -> (Map<String, Value>, String) {
        let mut k = self.calls.borrow_mut();
        k.validate_n += 1;
        k.raw = Some((
            raw.service.clone(),
            raw.max_cost_usd,
            raw.to_value().keys().cloned().collect(),
        ));
        let v = &self.c["validate"];
        (
            v["opts"].as_object().unwrap().clone(),
            v["err"].as_str().unwrap().to_string(),
        )
    }
    fn ucli_services(&self) -> Vec<UcliService> {
        self.calls.borrow_mut().services_called = true;
        self.c["services"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| UcliService {
                id: d["id"].as_str().unwrap().to_string(),
                models: d["models"].as_array().map_or_else(Vec::new, |m| {
                    m.iter().map(|x| x.as_str().unwrap().to_string()).collect()
                }),
            })
            .collect()
    }
    fn instructions_check(&self, workspace: &str) -> Option<Vec<bool>> {
        self.calls.borrow_mut().instr_ws = Some(workspace.to_string());
        let i = &self.c["instr"];
        if i.is_null() {
            return Some(vec![]);
        }
        if i.get("raise").is_some() {
            return None;
        }
        Some(
            i.get("files")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |f| {
                    f.iter()
                        .map(|x| x.get("over").is_some_and(pyc::truthy))
                        .collect()
                }),
        )
    }
    fn default_model_for(&self) -> String {
        self.calls.borrow_mut().default_called = true;
        self.c["default_model"].as_str().unwrap().to_string()
    }
    fn log_event(&self, event: &str, sid: &str, name: &str, workspace: &str) {
        self.calls
            .borrow_mut()
            .log
            .push((event.into(), sid.into(), name.into(), workspace.into()));
    }
}

fn load() -> Vec<Value> {
    serde_json::from_str::<Value>(include_str!("../../fixtures/brainopts_golden.json"))
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn brain_ucli_opts_matches_python() {
    let cases = load();
    assert!(cases.len() >= 50, "{}", cases.len());
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let cfg = BrainOptsCfg {
            sid: c["cfg"]["sid"].as_str().unwrap().into(),
            brain_name: c["cfg"]["brain_name"].as_str().unwrap().into(),
            brain_service: c["cfg"]["brain_service"].as_str().unwrap().into(),
            brain_max_cost_usd: c["cfg"]["brain_max_cost_usd"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap(),
        };
        let fake = Fake {
            c,
            calls: RefCell::new(Calls::default()),
        };
        let (opts, model, err) = brain_ucli_opts(
            &cfg,
            &fake,
            c["model"].as_str().unwrap(),
            c["workspace"].as_str().unwrap(),
        );
        let want = &c["want"];
        assert_eq!(Value::Object(opts), want["opts"], "{name}: opts");
        assert_eq!(model, want["model"].as_str().unwrap(), "{name}: model");
        assert_eq!(err, want["err"].as_str().unwrap(), "{name}: err");
        let k = fake.calls.borrow();
        let w = &want["calls"];
        assert_eq!(
            k.validate_n as u64,
            w["validate_n"].as_u64().unwrap(),
            "{name}: validate sayısı"
        );
        let (svc, usd, keys) = k.raw.clone().unwrap();
        assert_eq!(
            svc,
            w["raw"]["service"].as_str().unwrap(),
            "{name}: ham hizmet"
        );
        match w["raw"]["max_cost_usd"].as_str() {
            None => assert_eq!(usd, None, "{name}: tavan yok"),
            Some(r) => {
                let (g, p) = (usd.unwrap(), r.parse::<f64>().unwrap());
                assert!(
                    g == p || (g.is_nan() && p.is_nan()),
                    "{name}: tavan {g} != {p}"
                );
            }
        }
        let want_keys: Vec<&str> = w["raw"]["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        assert_eq!(
            keys.iter().map(String::as_str).collect::<Vec<_>>(),
            want_keys,
            "{name}: ham anahtar sırası"
        );
        assert_eq!(
            k.services_called,
            w["services_called"].as_bool().unwrap(),
            "{name}: hizmetler çağrıldı mı"
        );
        assert_eq!(
            k.default_called,
            w["default_called"].as_bool().unwrap(),
            "{name}: varsayılan model çağrıldı mı"
        );
        assert_eq!(
            k.instr_ws.as_deref(),
            w["instr_ws"].as_str(),
            "{name}: talimat denetimi çalışma alanı"
        );
        let log: Vec<(String, String, String, String)> = w["log"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let s = |i: usize| r[i].as_str().unwrap().to_string();
                (s(0), s(1), s(2), s(3))
            })
            .collect();
        assert_eq!(k.log, log, "{name}: günlük");
    }
}

/// `to_value`: sonsuz tavan `"inf"` dizgesi, sonlu sayı, anahtar sırası.
#[test]
fn raw_to_value_shapes() {
    let v = |usd| {
        BrainRaw {
            service: "claude".into(),
            max_cost_usd: usd,
        }
        .to_value()
    };
    assert_eq!(
        serde_json::to_string(&v(None)).unwrap(),
        r#"{"service":"claude"}"#
    );
    assert_eq!(
        serde_json::to_string(&v(Some(1.5))).unwrap(),
        r#"{"service":"claude","max_cost_usd":1.5}"#
    );
    assert_eq!(
        serde_json::to_string(&v(Some(f64::INFINITY))).unwrap(),
        r#"{"service":"claude","max_cost_usd":"inf"}"#
    );
}
