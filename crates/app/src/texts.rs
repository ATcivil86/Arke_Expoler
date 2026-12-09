//! Texts built into the exe compressed (`build.rs`): the interface texts of `locales/*.yml`, the
//! changelogs and the license texts. Each is unpacked when something first asks for it.
//!
//! The interface texts are one block per language plus one for the keys, which the languages
//! share. Only the languages used are unpacked: the one shown, and English for a text it doesn't
//! have. `rust_i18n::i18n!` would keep every language uncompressed in the exe and load all of them
//! into memory at the first text.

use std::borrow::Cow;
use std::io::Read as _;
use std::sync::OnceLock;

/// Looked up for every text drawn, with keys of Arke's own: a fast hash will do.
type HashMap<K, V> = std::collections::HashMap<K, V, foldhash::fast::RandomState>;

/// `(language, its texts packed)`, in the order of [`TABLES`].
const LANGUAGES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/languages.rs"));
const KEYS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/keys.z"));

/// What stands for a text a language doesn't have.
const NONE: &str = "\u{1}";

/// The text `packed` holds.
pub(crate) fn unpack(packed: &[u8]) -> String {
    let mut text = String::new();
    if let Err(err) = flate2::read::ZlibDecoder::new(packed).read_to_string(&mut text) {
        // Packed by this build and part of the exe: only a damaged exe gets here.
        log::error!("a text built into Arke can't be unpacked: {err}");
    }
    text
}

/// `packed`'s NUL-separated texts. They are used for as long as Arke runs.
fn table(packed: &[u8]) -> Vec<&'static str> {
    let text: &'static str = Box::leak(unpack(packed).into_boxed_str());
    text.split('\0').collect()
}

/// Each key's place in the languages' tables.
fn places() -> &'static HashMap<&'static str, usize> {
    static PLACES: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    PLACES.get_or_init(|| table(KEYS).into_iter().zip(0..).collect())
}

/// The texts of `locale`; `None` for a language Arke doesn't have.
fn language(locale: &str) -> Option<&'static [&'static str]> {
    static TABLES: [OnceLock<Vec<&'static str>>; LANGUAGES.len()] =
        [const { OnceLock::new() }; LANGUAGES.len()];
    let at = LANGUAGES.iter().position(|(name, _)| *name == locale)?;
    Some(TABLES[at].get_or_init(|| table(LANGUAGES[at].1)))
}

/// The interface texts, for `t!`.
pub(crate) struct Packed;

impl rust_i18n::Backend for Packed {
    fn available_locales(&self) -> Vec<Cow<'_, str>> {
        LANGUAGES
            .iter()
            .map(|(name, _)| Cow::Borrowed(*name))
            .collect()
    }

    fn translate(&self, locale: &str, key: &str) -> Option<Cow<'_, str>> {
        let texts = language(locale)?;
        let text = *texts.get(*places().get(key)?)?;
        (text != NONE).then_some(Cow::Borrowed(text))
    }

    fn messages_for_locale(&self, locale: &str) -> Option<Vec<(Cow<'_, str>, Cow<'_, str>)>> {
        let texts = language(locale)?;
        Some(
            places()
                .iter()
                .filter_map(|(key, at)| Some((*key, *texts.get(*at)?)))
                .filter(|(_, text)| *text != NONE)
                .map(|(key, text)| (Cow::Borrowed(key), Cow::Borrowed(text)))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use rust_i18n::Backend as _;

    use super::*;

    /// Every text of `locales/*.yml` comes out as written there, in every language.
    #[test]
    fn every_text_comes_out_as_written() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/locales");
        let written = rust_i18n_support::load_locales(dir, |_| false);
        assert!(written.len() >= 10, "{} languages", written.len());
        assert_eq!(Packed.available_locales().len(), written.len());
        for (locale, texts) in written {
            assert!(texts.len() > 1000, "{locale} has {} texts", texts.len());
            for (key, text) in &texts {
                assert_eq!(
                    Packed.translate(&locale, key).as_deref(),
                    Some(text.as_str()),
                    "{locale} {key}"
                );
            }
            let all = Packed.messages_for_locale(&locale).unwrap();
            assert_eq!(all.len(), texts.len(), "{locale}");
        }
        assert_eq!(Packed.translate("en", "no.such.key"), None);
        assert_eq!(Packed.translate("xx", "conflict.go"), None);
    }
}
