//! Kimlik belgelerinin SALT OKUNUR yükleyicileri (Python `steward.load_*`, `web_steward._ownership_index`/`_world`).
//!
//! Okuma `cops-ep-steward::store::load` üzerinden: `store_backend` kipine uyar (db kipte DB doğru kaynak). Python bozuk
//! belgede varsayılana düşüp kanıt yedeği YAZAR; gölge motor yazmaz, bozuk belge = o kimliğin tick'i hata satırı.
use crate::convert::to_value;
use cops_ep_steward::{post, resolver, store};
use cops_state::settings::Settings;
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::consts_gen::PHASES;
use cops_steward_core::identity::{
    build_ownership_index, coerce_bool, from_dict, normalize_host, valid_name, OwnershipIndex,
};
use cops_steward_core::types::{Config, Idea, Project, Question, World};
use cops_steward_core::world::world_for;
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub type Doc = Map<String, Value>;
pub type R<T> = Result<T, String>;

pub struct Reader {
    docs: StateDocs,
}

impl Reader {
    /// `root` = `CLAUDEOPS_DIR` karşılığı (testte geçici dizin).
    pub fn new(root: &Path) -> Reader {
        Reader {
            docs: StateDocs::new(StateDir::at(root)),
        }
    }

    /// GÖLGE tick'in okuyucusu: `db`/`dual` kipte eksik/farklı belgeyi canlı `claudeops.db`ye İÇE AKTARMAZ (R1-11). [`Self::append_log`]
    /// de bununla çalışmaz; kilidi tutan motor [`Reader::new`] kullanır.
    pub fn read_only(root: &Path) -> Reader {
        Reader {
            docs: StateDocs::new(StateDir::at(root)).into_read_only(),
        }
    }

    /// TEK yazma istisnası (C8c olay günlüğü): kimliğin `log.jsonl`ine Python `log_event` ile aynı biçimde (kilitli, tekilleştirmeli,
    /// db aynalı) satır ekler. `now` epoch saniye; damga yerel saat `%Y-%m-%dT%H:%M:%S`. Hata yutulur.
    pub fn append_log(&self, sid: &str, event: &str, fields: Vec<(&str, Json)>, now: f64) {
        use chrono::TimeZone;
        let stamp = chrono::Local
            .timestamp_opt(now as i64, 0)
            .single()
            .map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string())
            .unwrap_or_default();
        cops_ep_steward::logwrite::log_event(
            &self.docs,
            &self.root(sid),
            event,
            fields,
            &stamp,
            now,
        );
    }

    pub fn state_root(&self) -> &Path {
        self.docs.dir().root()
    }

    pub fn settings(&self) -> R<Settings> {
        store::settings(&self.docs).ok_or_else(|| "settings unreadable".to_string())
    }

    /// Kimliğin kökü (`paths_for(sid).root`).
    pub fn root(&self, sid: &str) -> PathBuf {
        store::root(&self.docs, sid)
    }

    /// Gölgede koşacak kimlikler: ayardaki kimlikler, reviewer'lar hariç (reviewer kolu C9).
    pub fn sids(&self, s: &Settings) -> Vec<String> {
        let rv = post::reviewer_ids(s);
        s.steward_ids()
            .into_iter()
            .filter(|x| !rv.contains(x))
            .collect()
    }

    /// `steward_config(sid)` -> çekirdek `Config`.
    pub fn config(&self, s: &Settings, sid: &str) -> R<Config> {
        let c = s
            .steward_config(sid)
            .map_err(|e| format!("steward_config: {e:?}"))?;
        serde_json::from_value(to_value(&c.to_json())?).map_err(|e| format!("config: {e}"))
    }

    /// `panic_active()`: makine geneli `steward/PANIC` dosyası.
    pub fn panic_active(&self) -> bool {
        self.root("default").join("PANIC").exists()
    }

    fn doc(&self, path: &Path) -> R<Option<Value>> {
        match store::load(&self.docs, path) {
            None => Err(format!("unreadable: {}", path.display())),
            Some(None) => Ok(None),
            Some(Some(j)) => Ok(Some(to_value(&j)?)),
        }
    }

    /// `load_projects`: nesne değerli, `valid_name` anahtarlar; faz dışı -> `planned`, `host` normalleşir, `only_task`
    /// yalnız `True` iken açık. Python `_from_dict` türe bakmaz; burada tür uyuşmazlığı hata olur (bilinen fark).
    pub fn projects(&self, sid: &str) -> R<IndexMap<String, Project>> {
        let mut out = IndexMap::new();
        let Some(Value::Object(raw)) = self.doc(&self.root(sid).join("projects.json"))? else {
            return Ok(out);
        };
        for (name, d) in raw {
            let Value::Object(mut d) = d else { continue };
            if !valid_name(&name) {
                continue;
            }
            d.insert("name".into(), Value::String(name.clone()));
            let host = normalize_host(d.get("host").unwrap_or(&Value::Null));
            d.insert("host".into(), Value::String(host));
            let only = coerce_bool(d.get("only_task").unwrap_or(&Value::Null)) == Some(true);
            d.insert("only_task".into(), Value::Bool(only));
            let mut p: Project = from_dict(&d).map_err(|e| format!("project {name}: {e}"))?;
            if !PHASES.contains(&p.phase.as_str()) {
                p.phase = "planned".into();
            }
            out.insert(name, p);
        }
        Ok(out)
    }

    /// `load_state`: nesne değilse boş.
    pub fn state(&self, sid: &str) -> R<Doc> {
        Ok(match self.doc(&self.root(sid).join("state.json"))? {
            Some(Value::Object(m)) => m,
            _ => Doc::new(),
        })
    }

    fn id_list<T: cops_steward_core::identity::FromDict>(
        &self,
        sid: &str,
        file: &str,
    ) -> R<Vec<T>> {
        let Some(Value::Array(raw)) = self.doc(&self.root(sid).join(file))? else {
            return Ok(Vec::new());
        };
        raw.iter()
            .filter_map(Value::as_object)
            .filter(|d| d.get("id").is_some_and(cops_steward_core::pyc::truthy))
            .map(|d| from_dict(d).map_err(|e| format!("{file}: {e}")))
            .collect()
    }

    /// `load_questions`
    pub fn questions(&self, sid: &str) -> R<Vec<Question>> {
        let qs: Vec<Question> = self.id_list(sid, "questions.json")?;
        Ok(qs
            .into_iter()
            .map(cops_steward_core::questions::own_source)
            .collect())
    }

    /// `load_ideas`
    pub fn ideas(&self, sid: &str) -> R<Vec<Idea>> {
        self.id_list(sid, "ideas.json")
    }

    /// `steward.card_path(name)`: `<default kök>/cards/<ad>.json` (kartlar kimlikler arasında ORTAKTIR).
    pub fn card_path(&self, name: &str) -> PathBuf {
        self.root("default")
            .join("cards")
            .join(format!("{name}.json"))
    }

    /// `load_card`: belge yok ya da nesne değilse `None`. Okunamayan/bozuk belge `Err` (Python bozuğu `None` sayar ve kanıt yedeği yazar;
    /// çağıran Python gibi `.ok().flatten()` yapabilir).
    pub fn card(&self, name: &str) -> R<Option<Doc>> {
        Ok(match self.doc(&self.card_path(name))? {
            Some(Value::Object(m)) => Some(m),
            _ => None,
        })
    }

    /// `load_cards`: dizin adına göre sıralı, `valid_name` ve nesne olan kartlar (okunamayan kart atlanır).
    pub fn cards(&self) -> IndexMap<String, Doc> {
        let mut out = IndexMap::new();
        let dir = self.root("default").join("cards");
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return out;
        };
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        for fname in names {
            let Some(stem) = fname.strip_suffix(".json") else {
                continue;
            };
            if !valid_name(stem) {
                continue;
            }
            if let Ok(Some(c)) = self.card(stem) {
                out.insert(stem.to_string(), c);
            }
        }
        out
    }

    /// `steward_jobs.load_jobs`: listedeki nesneler.
    pub fn jobs(&self, sid: &str) -> R<Vec<Doc>> {
        Ok(match self.doc(&self.root(sid).join("jobs.json"))? {
            Some(Value::Array(a)) => a
                .into_iter()
                .filter_map(|v| v.as_object().cloned())
                .collect(),
            _ => Vec::new(),
        })
    }

    /// `_ownership_index()`: diskteki + ayardaki kimlikler, reviewer'ın projeleri sayılmaz, etkin beyin adları, servisler.
    pub fn ownership_index(&self, s: &Settings) -> R<OwnershipIndex> {
        let steward_dir = self.root("default");
        let cfg_ids = s.steward_ids();
        let mut brains: IndexMap<String, String> = IndexMap::new();
        for sid in &cfg_ids {
            if let Ok(c) = s.steward_config(sid) {
                brains.insert(sid.clone(), c.str_of("brain_name").to_string());
            }
        }
        let mut ids = post::discover_ids(&steward_dir);
        for sid in cfg_ids {
            if !ids.contains(&sid) {
                ids.push(sid);
            }
        }
        let rv = post::reviewer_ids(s);
        let mut names: IndexMap<String, Option<Vec<String>>> = IndexMap::new();
        let mut hosts: IndexMap<String, IndexMap<String, Value>> = IndexMap::new();
        for sid in ids {
            if rv.contains(&sid) {
                names.insert(sid.clone(), Some(Vec::new()));
                hosts.insert(sid, IndexMap::new());
                continue;
            }
            let path = self.root(&sid).join("projects.json");
            let (n, h) = resolver::project_meta(&self.docs, &path)
                .ok_or_else(|| format!("unreadable: {}", path.display()))?;
            let mut hs: Vec<(String, String)> = h.into_iter().collect();
            hs.sort();
            names.insert(sid.clone(), Some(n));
            hosts.insert(
                sid,
                hs.into_iter().map(|(k, v)| (k, Value::String(v))).collect(),
            );
        }
        let services: IndexMap<String, Value> =
            match self.doc(&steward_dir.join("services.json"))? {
                Some(Value::Object(m)) => m.into_iter().collect(),
                _ => IndexMap::new(),
            };
        Ok(build_ownership_index(
            &names,
            Some(&brains),
            Some(&services),
            Some(&hosts),
        ))
    }

    /// `_world(sid, cfg, starts_left, index)`: `owned` = `state.owned` (nesne değilse boş).
    pub fn world(
        &self,
        sid: &str,
        cfg: &Config,
        index: &OwnershipIndex,
        state: &Doc,
        starts_left: Option<i64>,
    ) -> World {
        let owned = state.get("owned").and_then(Value::as_object);
        world_for(sid, index, &cfg.brain_name, starts_left, owned)
    }

    /// `inst_mod.get_instance(name)["cwd"]` (`_cwd_resolver` yedeği); kayıt/alan yok ya da okunamayan = "".
    pub fn instance_cwd(&self, name: &str) -> String {
        cops_state::instances::Instances::new(&self.docs)
            .get(name)
            .and_then(|j| j.get("cwd").and_then(|c| c.as_str().map(str::to_string)))
            .unwrap_or_default()
    }

    /// `rv.load_findings(paths_for(rsid)).values()`: `findings.json` nesnesinin değerleri (dosya sırası); yok = boş.
    pub fn findings(&self, rsid: &str) -> R<Vec<Value>> {
        Ok(match self.doc(&self.root(rsid).join("findings.json"))? {
            Some(Value::Object(m)) => m.into_iter().map(|(_, v)| v).collect(),
            _ => Vec::new(),
        })
    }

    /// `rv.load_findings(...)` nesnesinin kendisi (`advance_candidates` girdisi); yok = boş nesne.
    pub fn findings_map(&self, rsid: &str) -> R<Doc> {
        Ok(match self.doc(&self.root(rsid).join("findings.json"))? {
            Some(Value::Object(m)) => m,
            _ => Doc::new(),
        })
    }

    /// Ders hedefi için `sw.load_state(paths_for(i))` (gölgede koşan kimlikler).
    pub fn all_states(&self, s: &Settings) -> Vec<Doc> {
        self.sids(s)
            .iter()
            .filter_map(|i| self.state(i).ok())
            .collect()
    }

    /// `inst_mod.get_instance(name)["cli"]` (`_project_cli` yedeği); yok = `claude` (Python `DEFAULT_CLI`).
    pub fn instance_cli(&self, name: &str) -> String {
        cops_state::instances::Instances::new(&self.docs)
            .get(name)
            .and_then(|j| j.get("cli").and_then(|c| c.as_str().map(str::to_string)))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "claude".to_string())
    }

    /// `instances.json` BİR kez: ad -> (cwd, cli). `_cwd_resolver`/`_project_cli` yedekleri her proje için belgeyi yeniden
    /// yüklemesin (160 projede tick dakikalarca sürüyordu).
    pub fn instance_index(&self) -> std::collections::HashMap<String, (String, String)> {
        cops_state::instances::Instances::new(&self.docs)
            .load()
            .into_iter()
            .map(|(n, j)| {
                let f = |k: &str| {
                    j.get(k)
                        .and_then(|c| c.as_str().map(str::to_string))
                        .unwrap_or_default()
                };
                let cli = f("cli");
                (
                    n,
                    (
                        f("cwd"),
                        if cli.is_empty() {
                            "claude".to_string()
                        } else {
                            cli
                        },
                    ),
                )
            })
            .collect()
    }
}
