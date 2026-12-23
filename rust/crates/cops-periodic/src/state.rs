//! C7 dilim 2: iş durumu SQLite'ta (`periodic.db`: WAL, 0600, `user_version` göçleri). Python `periodic_state.json`
//! (`{iş: {last_start,last_end,last_ok,fail_streak,last_msg,manifest,...}}`) devir anında BİR KEZ içe alınır ([`State::import_python_once`]);
//! sonra doğruluk kaynağı bu tablodur (iş başına devir: Python o işi `enabled=false` yapınca artık yazmaz). Girdi gövdesi JSON metni
//! olarak olduğu gibi saklanır (Python alanlarının hepsini korur; bilinmeyen alan kaybolmaz).
use cops_state::json::{Json, Map};
use rusqlite::{params, Connection, OptionalExtension};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Mutex;

const MIGRATIONS: [&str; 3] = [
    "
CREATE TABLE job_state(
  name TEXT PRIMARY KEY,
  entry_json TEXT NOT NULL,
  updated REAL NOT NULL);
CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT NOT NULL);
",
    // C7 dilim 4: iş başına devir kaydı. Satır VAR = iş Rust'ın (Python o işi koşmaz); `enabled_json` Rust'ın kendi `enabled` değeri.
    "CREATE TABLE owner(job TEXT PRIMARY KEY, enabled_json TEXT NOT NULL, since REAL NOT NULL);",
    // Dilim 16 (a): `Unsupported` tekrar sayacı (iş başına; yürütücü hiçbir şey yazmadığı için sayaç başka yerde tutulamaz).
    "CREATE TABLE unsupported(job TEXT PRIMARY KEY, n INTEGER NOT NULL, first_at REAL NOT NULL, last_at REAL NOT NULL, last_msg TEXT NOT NULL);",
];

#[derive(Debug)]
pub struct StateError(pub String);
impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "periodic durum: {}", self.0)
    }
}
impl std::error::Error for StateError {}
impl From<rusqlite::Error> for StateError {
    fn from(e: rusqlite::Error) -> Self {
        StateError(e.to_string())
    }
}
/// `(iş, sayı, ilk, son, son ileti)`.
pub type UnsupportedRow = (String, i64, f64, f64, String);
type R<T> = Result<T, StateError>;

pub struct State {
    conn: Mutex<Connection>,
}

/// `import_python_once` sonucu.
#[derive(Debug, PartialEq)]
pub enum Import {
    /// Daha önce içe alınmıştı (dosya artık okunmaz).
    Already,
    /// Dosya yok ya da bozuk: işaret konmadı, sonra yeniden denenir.
    NoFile,
    /// `n` iş girdisi alındı, işaret kondu.
    Imported(usize),
}

impl State {
    pub fn open(path: &Path) -> R<State> {
        cops_state::paths::guard_write(path);
        let new = !path.exists();
        let c = Connection::open(path)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        if new {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| StateError(e.to_string()))?;
        }
        c.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        c.execute_batch("PRAGMA synchronous=NORMAL")?;
        let ver: usize = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if ver > MIGRATIONS.len() {
            return Err(StateError(format!("şema {ver} bu kodun bildiğinden yeni")));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(ver) {
            c.execute_batch(&format!(
                "BEGIN; {sql} PRAGMA user_version={}; COMMIT;",
                i + 1
            ))?;
        }
        Ok(State {
            conn: Mutex::new(c),
        })
    }

    /// Bellekte boş durum (hiçbir dosya oluşturmaz): salt okur komutlar devir kaydı yokken kullanır.
    pub fn open_memory() -> R<State> {
        let c = Connection::open_in_memory()?;
        for (i, sql) in MIGRATIONS.iter().enumerate() {
            c.execute_batch(&format!(
                "BEGIN; {sql} PRAGMA user_version={}; COMMIT;",
                i + 1
            ))?;
        }
        Ok(State {
            conn: Mutex::new(c),
        })
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, name: &str) -> R<Option<Map>> {
        let raw: Option<String> = self
            .c()
            .query_row(
                "SELECT entry_json FROM job_state WHERE name=?1",
                [name],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|s| as_map(&s)))
    }

    /// Tüm girdiler (ada göre sıralı).
    pub fn all(&self) -> R<Map> {
        let c = self.c();
        let mut st = c.prepare("SELECT name, entry_json FROM job_state ORDER BY name")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Map::new();
        for row in rows {
            let (n, s) = row?;
            if let Some(m) = as_map(&s) {
                out.insert(n, Json::Object(m));
            }
        }
        Ok(out)
    }

    /// Devredilmiş işler -> Rust'ın `enabled` değeri.
    pub fn owners(&self) -> R<crate::config::Owners> {
        let c = self.c();
        let mut st = c.prepare("SELECT job, enabled_json FROM owner ORDER BY job")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = crate::config::Owners::new();
        for row in rows {
            let (j, e) = row?;
            out.insert(j, Json::parse(&e).unwrap_or(Json::Str("off".into())));
        }
        Ok(out)
    }

    /// Devir kaydını yazar/günceller (`enabled` Rust'ın değeri).
    pub fn set_owner(&self, job: &str, enabled: &Json) -> R<()> {
        self.c().execute(
            "INSERT INTO owner(job, enabled_json, since) VALUES(?1, ?2, ?3)
             ON CONFLICT(job) DO UPDATE SET enabled_json=excluded.enabled_json",
            params![job, enabled.to_compact(), cops_state::now()],
        )?;
        Ok(())
    }

    pub fn clear_owner(&self, job: &str) -> R<bool> {
        Ok(self.c().execute("DELETE FROM owner WHERE job=?1", [job])? > 0)
    }

    /// Yalnız bu işin girdisini yazar (diğerlerine dokunmaz; Python `_save_job_state` ile aynı sözleşme).
    /// `Unsupported` sayacını bir artırır (iş başına tek satır); yeni değer döner.
    pub fn note_unsupported(&self, job: &str, now: f64, msg: &str) -> R<i64> {
        let c = self.conn.lock().map_err(|_| StateError("kilit".into()))?;
        c.execute(
            "INSERT INTO unsupported(job,n,first_at,last_at,last_msg) VALUES(?1,1,?2,?2,?3) \
             ON CONFLICT(job) DO UPDATE SET n=n+1,last_at=?2,last_msg=?3",
            params![job, now, msg],
        )?;
        Ok(c.query_row(
            "SELECT n FROM unsupported WHERE job=?1",
            params![job],
            |r| r.get(0),
        )?)
    }

    /// `(iş, sayı, ilk, son, son ileti)`, ada göre.
    pub fn unsupported_counts(&self) -> R<Vec<UnsupportedRow>> {
        let c = self.conn.lock().map_err(|_| StateError("kilit".into()))?;
        let mut q =
            c.prepare("SELECT job,n,first_at,last_at,last_msg FROM unsupported ORDER BY job")?;
        let rows = q.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn put(&self, name: &str, entry: &Map) -> R<()> {
        self.c().execute(
            "INSERT INTO job_state(name, entry_json, updated) VALUES(?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET entry_json=excluded.entry_json, updated=excluded.updated",
            params![name, Json::Object(entry.clone()).to_compact(), cops_state::now()],
        )?;
        Ok(())
    }

    pub fn remove(&self, name: &str) -> R<bool> {
        Ok(self
            .c()
            .execute("DELETE FROM job_state WHERE name=?1", [name])?
            > 0)
    }

    /// Python `periodic_state.json`'u bir kez alır. Var olan Rust girdisi EZİLMEZ (Rust zaten koşmuşsa o yeni). Bozuk/yoksa işaret yok.
    pub fn import_python_once(&self, json_path: &Path) -> R<Import> {
        {
            let c = self.c();
            let done: Option<String> = c
                .query_row("SELECT v FROM meta WHERE k='imported_py'", [], |r| r.get(0))
                .optional()?;
            if done.is_some() {
                return Ok(Import::Already);
            }
        }
        let Ok(text) = std::fs::read_to_string(json_path) else {
            return Ok(Import::NoFile);
        };
        let Ok(Json::Object(doc)) = Json::parse(&text) else {
            return Ok(Import::NoFile);
        };
        let mut c = self.c();
        let tx = c.transaction()?;
        let mut n = 0;
        for (name, v) in &doc {
            let Json::Object(m) = v else { continue };
            let k = tx.execute(
                "INSERT OR IGNORE INTO job_state(name, entry_json, updated) VALUES(?1, ?2, ?3)",
                params![
                    name,
                    Json::Object(m.clone()).to_compact(),
                    cops_state::now()
                ],
            )?;
            n += k;
        }
        tx.execute(
            "INSERT INTO meta(k, v) VALUES('imported_py', ?1)",
            [cops_state::now().to_string()],
        )?;
        tx.commit()?;
        Ok(Import::Imported(n))
    }
}

fn as_map(s: &str) -> Option<Map> {
    match Json::parse(s) {
        Ok(Json::Object(m)) => Some(m),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ok: bool) -> Map {
        let mut m = Map::new();
        m.insert("last_ok".into(), Json::Bool(ok));
        m.insert("fail_streak".into(), Json::Int(2));
        m.insert("last_msg".into(), Json::Str("çok-bayt ü".into()));
        m
    }

    fn open_tmp() -> (tempfile::TempDir, State) {
        let d = tempfile::tempdir().unwrap();
        let s = State::open(&d.path().join("periodic.db")).unwrap();
        (d, s)
    }

    #[test]
    fn put_get_roundtrip_and_isolation() {
        let (_d, s) = open_tmp();
        assert!(s.get("a").unwrap().is_none());
        s.put("a", &entry(true)).unwrap();
        s.put("b", &entry(false)).unwrap();
        s.put("a", &entry(false)).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap(), entry(false));
        assert_eq!(s.all().unwrap().len(), 2);
        assert!(s.remove("b").unwrap());
        assert!(!s.remove("b").unwrap());
    }

    #[test]
    fn db_is_private_wal_and_reopen_keeps_data() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("periodic.db");
        State::open(&p).unwrap().put("a", &entry(true)).unwrap();
        let s = State::open(&p).unwrap();
        assert!(s.get("a").unwrap().is_some());
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn import_once_keeps_unknown_fields_and_never_overwrites() {
        let (d, s) = open_tmp();
        let j = d.path().join("periodic_state.json");
        std::fs::write(
            &j,
            r#"{"orphan_watch":{"last_ok":true,"extra":{"x":[1,2]}},"junk":5,"host_probe":{"last_ok":false}}"#,
        )
        .unwrap();
        s.put("host_probe", &entry(true)).unwrap(); // Rust zaten koşmuş
        assert_eq!(s.import_python_once(&j).unwrap(), Import::Imported(1));
        let o = s.get("orphan_watch").unwrap().unwrap();
        assert!(o.contains_key("extra"));
        assert_eq!(s.get("host_probe").unwrap().unwrap(), entry(true));
        assert!(s.get("junk").unwrap().is_none());
        // ikinci kez: dosya değişse de okunmaz
        std::fs::write(&j, r#"{"new":{"a":1}}"#).unwrap();
        assert_eq!(s.import_python_once(&j).unwrap(), Import::Already);
        assert!(s.get("new").unwrap().is_none());
    }

    #[test]
    fn import_missing_or_corrupt_sets_no_marker() {
        let (d, s) = open_tmp();
        let j = d.path().join("periodic_state.json");
        assert_eq!(s.import_python_once(&j).unwrap(), Import::NoFile);
        std::fs::write(&j, "{bozuk").unwrap();
        assert_eq!(s.import_python_once(&j).unwrap(), Import::NoFile);
        std::fs::write(&j, r#"{"a":{"k":1}}"#).unwrap();
        assert_eq!(s.import_python_once(&j).unwrap(), Import::Imported(1));
    }

    #[test]
    fn newer_schema_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("periodic.db");
        State::open(&p).unwrap();
        Connection::open(&p)
            .unwrap()
            .execute_batch("PRAGMA user_version=99")
            .unwrap();
        assert!(State::open(&p).is_err());
    }
}
