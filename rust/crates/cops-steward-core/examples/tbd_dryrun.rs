//! SALT OKUR kuru koşu: `cargo run -p cops-steward-core --example tbd_dryrun -- DOSYA...` (proje dosyalarına yazmaz).
//! Çıktı TSV: dosya, kimlik, satır, durum, gerekçe, soru türü, başlık. Özet stderr'e.
use cops_steward_core::tbd_formats::{parse, Ask, Shape};
fn main() {
    let (mut all, mut open, mut q) = (0, 0, 0);
    for f in std::env::args().skip(1) {
        let Ok(t) = std::fs::read_to_string(&f) else { continue };
        for it in parse(&t) {
            all += 1;
            open += usize::from(!it.closed);
            q += usize::from(!it.closed && it.ask.is_some());
            let ask = match it.ask {
                Some(Ask::Strong) => "strong",
                Some(Ask::Weak) => "weak",
                Some(Ask::Section) => "section",
                None => "-",
            };
            let shape = match it.shape { Shape::Id => "id", Shape::TableRow => "table", Shape::SoruBlock => "soru" };
            println!("{f}\t{}\t{}\t{}\t{}\t{ask}\t{shape}\t{}\t{}", it.id, it.line, if it.closed { "closed" } else { "open" }, it.why, it.end, it.title.replace('\t', " "));
        }
    }
    eprintln!("items={all} open={open} open_questions={q}");
}
