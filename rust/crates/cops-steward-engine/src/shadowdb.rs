//! Gölge motorun KENDİ db'si (`steward_engine.db`; 0600, WAL, `user_version` göçleri, ORM yok). Python'un
//! `claudeops.db`sine dokunulmaz. Motorun yazdığı TEK yer burasıdır.
use rusqlite::{params, Connection};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Göçler: SONA eklenir, eskisi değişmez (`user_version` = uygulanan sayı).
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE shadow_tick (
        id INTEGER PRIMARY KEY,
        sid TEXT NOT NULL,
        at REAL NOT NULL,
        mode TEXT NOT NULL,
        skipped TEXT NOT NULL DEFAULT '',
        actions TEXT NOT NULL DEFAULT '[]',
        dry TEXT NOT NULL DEFAULT '[]',
        idle_why TEXT,
        logs TEXT NOT NULL DEFAULT '[]',
        gaps TEXT NOT NULL DEFAULT '[]',
        error TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX shadow_tick_sid_at ON shadow_tick (sid, at);",
    // C8c: motorun kalıcı belleği (Python'da süreç belleği olanlar; TBD#488). Tasarım 2.3/2.4: ayrı db dosyası, Python'a dokunmaz.
    "CREATE TABLE steward_engine_mem (
        sid TEXT NOT NULL,
        key TEXT NOT NULL,
        json TEXT NOT NULL,
        updated_at REAL NOT NULL,
        PRIMARY KEY (sid, key)
    );",
];

/// Bir gölge tick'in kaydı. JSON alanlar metin olarak saklanır.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShadowRow {
    pub sid: String,
    pub at: f64,
    pub mode: String,
    /// boş değilse tick koşmadı (`disabled` gibi); `actions` boş
    pub skipped: String,
    pub actions: String,
    pub dry: String,
    pub idle_why: Option<String>,
    pub logs: String,
    pub gaps: String,
    pub error: String,
    /// Canlı tick'in uygulama sonrası adımları için plan (DB'ye yazılmaz; yalnız ön-adım kancası verildiyse dolu).
    pub post: Option<Box<crate::tickpost::PostPlan>>,
}

pub struct ShadowDb {
    conn: Connection,
}

impl ShadowDb {
    /// Dosyayı 0600 açar (yoksa oluşturur), WAL'a alır, göçleri uygular.
    pub fn open(path: &Path) -> Result<ShadowDb, String> {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        let have: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let have = usize::try_from(have).map_err(|_| "negative user_version".to_string())?;
        if have > MIGRATIONS.len() {
            return Err(format!("db newer than engine: user_version {have}"));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(have) {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            tx.execute_batch(sql)
                .map_err(|e| format!("migration {}: {e}", i + 1))?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(ShadowDb { conn })
    }

    /// `steward_engine_mem` yazımı (kimlik, anahtar) -> JSON; var olanı değiştirir.
    pub fn mem_put(
        &self,
        sid: &str,
        key: &str,
        v: &serde_json::Value,
        at: f64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO steward_engine_mem (sid, key, json, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (sid, key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
                params![sid, key, v.to_string(), at],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn mem_get(&self, sid: &str, key: &str) -> Result<Option<serde_json::Value>, String> {
        let text: Option<String> = match self.conn.query_row(
            "SELECT json FROM steward_engine_mem WHERE sid = ?1 AND key = ?2",
            params![sid, key],
            |r| r.get(0),
        ) {
            Ok(t) => Some(t),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.to_string()),
        };
        text.map(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
            .transpose()
    }

    pub fn insert(&self, r: &ShadowRow) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO shadow_tick (sid, at, mode, skipped, actions, dry, idle_why, logs, gaps, error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![r.sid, r.at, r.mode, r.skipped, r.actions, r.dry, r.idle_why, r.logs, r.gaps, r.error],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Kimliğin `since` (dahil) sonrası kayıtları, eskiden yeniye.
    pub fn since(&self, sid: &str, since: f64) -> Result<Vec<ShadowRow>, String> {
        self.select(
            "WHERE sid = ?1 AND at >= ?2 ORDER BY at, id",
            params![sid, since],
        )
    }

    /// Kimliğin son `n` kaydı (yeniden eskiye).
    pub fn recent(&self, sid: &str, n: i64) -> Result<Vec<ShadowRow>, String> {
        self.select(
            "WHERE sid = ?1 ORDER BY at DESC, id DESC LIMIT ?2",
            params![sid, n],
        )
    }

    fn select(&self, tail: &str, p: impl rusqlite::Params) -> Result<Vec<ShadowRow>, String> {
        let sql = format!(
            "SELECT sid, at, mode, skipped, actions, dry, idle_why, logs, gaps, error FROM shadow_tick {tail}"
        );
        let mut st = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = st
            .query_map(p, |r| {
                Ok(ShadowRow {
                    sid: r.get(0)?,
                    at: r.get(1)?,
                    mode: r.get(2)?,
                    skipped: r.get(3)?,
                    actions: r.get(4)?,
                    dry: r.get(5)?,
                    idle_why: r.get(6)?,
                    logs: r.get(7)?,
                    gaps: r.get(8)?,
                    error: r.get(9)?,
                    post: None,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
}
