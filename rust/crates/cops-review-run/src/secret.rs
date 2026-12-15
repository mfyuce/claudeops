//! API anahtarı ve ortam değerleri: `Debug` değeri ASLA basmaz (günlük/panik iletisi sızdırmasın).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

/// Anahtar tipi (`UCLI_API_KEY`, `ANTHROPIC_API_KEY`).
pub type ApiKey = Secret;

impl Secret {
    pub fn new(v: impl Into<String>) -> Self {
        Secret(v.into())
    }
    /// Değere erişim yalnız süreç ortamını kurarken (argv'ye GİRMEZ).
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// Süreç ortamına eklenecek (ad, değer) çiftleri; sıra Python sözlük ekleme sırasıdır.
pub type EnvPairs = Vec<(String, Secret)>;
