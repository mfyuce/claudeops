//! B2b: tek kullanımlık, kısa ömürlü WebSocket bileti deposu (Python `ws_ticket.py`nin Rust karşılığı; `docs/rs-ep-term.md`
//! "B2b").
//!
//! Python ile aynı: bilet `secrets.token_urlsafe(24)` biçimi (24 rastgele bayt, base64url, dolgusuz: 32 karakter), 30 sn
//! geçerli, BİR kez tüketilir (geçersiz/süresi dolmuş da tüketilir), yalnız bellekte (süreç yeniden başlayınca hepsi düşer;
//! istemci yeniden bilet alır), en çok [`MAX_PENDING`] bekleyen bilet (önce süresi dolanlar, sonra en erken bitecek olan atılır).
//!
//! Python'dan fark (kapalı yön): bilet, alındığı KİMLİĞE bağlıdır (`identity`: tek kullanıcıda o anki `web.token`un çerez özeti,
//! bkz. `cops_auth::Token::cookie_value`). Tüketen taraf kimliği karşılaştırır: token döndürülünce eski token'la alınmış bilet
//! geçmez (Python tek kullanıcıda kimliksiz bilet tutar ve kabul eder).
//!
//! Tek sahiplik: bir bilet YALNIZ onu veren depoda yaşar. `POST /api/ws-ticket`i o an kim cevaplıyorsa (Rust ya da `force_proxy`
//! ile Python) bilet onun deposuna girer; tüketen taraf önce kendi deposuna, bulamazsa ötekine bakar (ayrıntı belgede).
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Python `TTL_SECONDS`.
pub const TTL: Duration = Duration::from_secs(30);
/// Python `MAX_PENDING`.
pub const MAX_PENDING: usize = 256;

/// Tüketim sonucu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Consumed {
    /// Bu depoda hiç yok (başka depo vermiş olabilir ya da zaten tüketildi).
    Missing,
    /// Bu depoda vardı ama süresi dolmuştu (silindi).
    Expired,
    /// Geçerliydi (silindi); bağlı kimlik.
    Valid(String),
}

#[derive(Default)]
pub struct TicketStore {
    inner: Mutex<HashMap<String, (Instant, String)>>,
}

impl TicketStore {
    pub fn new() -> TicketStore {
        TicketStore::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Instant, String)>> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Yeni bilet; `identity` boş olamaz (boş kimliğe bilet verilmez: `None`). Rastgelelik okunamazsa `None`.
    pub fn issue(&self, identity: &str, now: Instant) -> Option<String> {
        if identity.is_empty() {
            return None;
        }
        let t = token_urlsafe_24()?;
        let mut g = self.lock();
        g.retain(|_, (exp, _)| *exp > now);
        while g.len() >= MAX_PENDING {
            let Some(oldest) = g
                .iter()
                .min_by_key(|(_, (exp, _))| *exp)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            g.remove(&oldest);
        }
        g.insert(t.clone(), (now + TTL, identity.to_string()));
        Some(t)
    }

    /// Bileti HER durumda siler (Python `consume_full`).
    pub fn consume(&self, ticket: &str, now: Instant) -> Consumed {
        if ticket.is_empty() {
            return Consumed::Missing;
        }
        match self.lock().remove(ticket) {
            None => Consumed::Missing,
            Some((exp, _)) if exp <= now => Consumed::Expired,
            Some((_, id)) => Consumed::Valid(id),
        }
    }

    /// Bekleyen bilet sayısı (süresi dolmuşlar dahil; testler ve tanı için).
    pub fn pending(&self) -> usize {
        self.lock().len()
    }
}

/// `secrets.token_urlsafe(24)`: `/dev/urandom`dan 24 bayt, base64url (dolgusuz). Okunamazsa `None` (bilet verilmez, kapalı yön).
fn token_urlsafe_24() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 24];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .ok()?;
    Some(b64url(&b))
}

/// base64url, dolgusuz (RFC 4648 §5).
pub fn b64url(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        let k = c.len() + 1;
        for i in 0..k {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_shape_is_token_urlsafe_24() {
        let s = TicketStore::new();
        let t = s.issue("id", Instant::now()).unwrap();
        assert_eq!(t.len(), 32);
        assert!(t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_ne!(t, s.issue("id", Instant::now()).unwrap());
    }

    #[test]
    fn b64url_matches_python() {
        // base64.urlsafe_b64encode(bytes(range(24))).rstrip(b"=")
        let b: Vec<u8> = (0u8..24).collect();
        assert_eq!(b64url(&b), "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(b64url(b"f"), "Zg");
    }

    #[test]
    fn single_use_and_expiry() {
        let s = TicketStore::new();
        let t0 = Instant::now();
        let a = s.issue("id-1", t0).unwrap();
        assert_eq!(s.consume(&a, t0), Consumed::Valid("id-1".into()));
        assert_eq!(s.consume(&a, t0), Consumed::Missing, "ikinci kullanım");
        let b = s.issue("id-1", t0).unwrap();
        assert_eq!(
            s.consume(&b, t0 + TTL),
            Consumed::Expired,
            "tam 30 sn: geçersiz"
        );
        assert_eq!(
            s.consume(&b, t0),
            Consumed::Missing,
            "süresi dolan da tüketildi"
        );
        let c = s.issue("id-1", t0).unwrap();
        assert_eq!(
            s.consume(&c, t0 + TTL - Duration::from_millis(1)),
            Consumed::Valid("id-1".into())
        );
        assert_eq!(s.consume("", t0), Consumed::Missing);
        assert_eq!(s.issue("", t0), None, "kimliksiz bilet yok");
    }

    #[test]
    fn pending_is_capped_oldest_first_and_expired_swept() {
        let s = TicketStore::new();
        let t0 = Instant::now();
        let first = s.issue("x", t0).unwrap();
        let mut last = String::new();
        for i in 1..=MAX_PENDING {
            last = s.issue("x", t0 + Duration::from_millis(i as u64)).unwrap();
        }
        assert_eq!(s.pending(), MAX_PENDING);
        assert_eq!(s.consume(&first, t0), Consumed::Missing, "en eski atıldı");
        // hepsinin süresi dolunca yeni bilet eskileri süpürür
        s.issue("x", t0 + TTL + Duration::from_secs(1)).unwrap();
        assert_eq!(s.pending(), 1);
        assert_eq!(s.consume(&last, t0), Consumed::Missing);
    }
}
