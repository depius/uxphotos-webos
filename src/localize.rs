use crate::model::Language;
use chrono::{Datelike, NaiveDate};
use std::{collections::BTreeMap, sync::OnceLock};

type Catalog = BTreeMap<String, BTreeMap<String, String>>;

pub fn translated(language: Language, english: &'static str) -> &'static str {
    static MESSAGES: OnceLock<Catalog> = OnceLock::new();
    MESSAGES
        .get_or_init(|| {
            serde_json::from_str(include_str!("../assets/locales/messages.json"))
                .expect("validated localization catalog")
        })
        .get(english)
        .and_then(|row| row.get(language.code()))
        .map_or(english, String::as_str)
}

#[derive(serde::Deserialize)]
struct Format {
    months: [String; 12],
    date: String,
    group: String,
}

fn format(language: Language) -> &'static Format {
    static FORMATS: OnceLock<BTreeMap<String, Format>> = OnceLock::new();
    &FORMATS.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/locales/formats.json"))
            .expect("validated locale formats")
    })[language.code()]
}

pub fn month(language: Language, date: NaiveDate) -> String {
    format!(
        "{} {}",
        format(language).months[date.month0() as usize],
        date.year()
    )
}

pub fn date(language: Language, date: NaiveDate) -> String {
    let rule = &format(language).date;
    let mut result = String::new();
    let mut chars = rule.chars().peekable();
    while let Some(ch) = chars.next() {
        let value = match ch {
            'y' => date.year(),
            'M' => date.month() as i32,
            'd' => date.day() as i32,
            _ => {
                result.push(ch);
                continue;
            }
        };
        let mut width = 1;
        while chars.next_if_eq(&ch).is_some() {
            width += 1;
        }
        result.push_str(&format!("{value:0width$}"));
    }
    result
}

pub fn number(language: Language, value: u64) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index != 0 && (digits.len() - index) % 3 == 0 {
            result.push_str(&format(language).group);
        }
        result.push(ch);
    }
    result
}

pub fn photographs(language: Language, n: u64) -> String {
    let few = matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14);
    let one = n % 10 == 1 && n % 100 != 11;
    let forms = match language {
        Language::En => ["photo", "photos", "photos"],
        Language::Sl => ["fotografija", "fotografije", "fotografij"],
        Language::De => ["Foto", "Fotos", "Fotos"],
        Language::Fr => ["photo", "photos", "photos"],
        Language::It => ["foto", "foto", "foto"],
        Language::Es => ["foto", "fotos", "fotos"],
        Language::Pt => ["foto", "fotos", "fotos"],
        Language::Nl => ["foto", "foto’s", "foto’s"],
        Language::Pl => ["zdjęcie", "zdjęcia", "zdjęć"],
        Language::Cs => ["fotografie", "fotografie", "fotografií"],
        Language::Hr => ["fotografija", "fotografije", "fotografija"],
        Language::Hu => ["fénykép", "fénykép", "fénykép"],
        Language::Ru => ["фотография", "фотографии", "фотографий"],
    };
    let index = match language {
        Language::Sl => match n % 100 {
            1 => 0,
            2 => return format!("{} fotografiji", number(language, n)),
            3 | 4 => 1,
            _ => 2,
        },
        Language::Ru | Language::Hr if one => 0,
        Language::Pl | Language::Ru | Language::Hr if few => 1,
        Language::Cs if (2..=4).contains(&n) => 1,
        Language::Fr | Language::Pt if n == 0 => 0,
        _ if n == 1 => 0,
        _ => 2,
    };
    format!("{} {}", number(language, n), forms[index])
}
