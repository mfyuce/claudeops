//! İki Rust JSON ayrıştırıcısı aynı derinlik sınırını uygular: aynı anda en çok 512 açık dizi/nesne (Python
//! `jsonbound.too_deep` ve `settings._too_deep` ile aynı sayım).
use cops_providers::pyjson;
use cops_state::json::Json;

#[test]
fn both_parsers_share_the_container_bound() {
    for (n, allowed) in [(511usize, true), (512, true), (513, false), (600, false)] {
        for inner in ["", "1"] {
            let arrays = format!("{}{inner}{}", "[".repeat(n), "]".repeat(n));
            assert_eq!(
                Json::parse(&arrays).is_ok(),
                allowed,
                "state dizi {n} {inner:?}"
            );
            assert_eq!(
                pyjson::Py::parse(&arrays).is_some(),
                allowed,
                "providers dizi {n} {inner:?}"
            );
        }
        let objects = format!("{}1{}", r#"{"a":"#.repeat(n), "}".repeat(n));
        assert_eq!(Json::parse(&objects).is_ok(), allowed, "state nesne {n}");
        assert_eq!(
            pyjson::Py::parse(&objects).is_some(),
            allowed,
            "providers nesne {n}"
        );
    }
}
