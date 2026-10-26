// SPDX-License-Identifier: GPL-3.0-only

//! The interface font in a weight it actually has.
//!
//! cosmic-text only takes a face of the exact weight asked for (or a variable
//! one covering it); for any other weight it falls back to a different family.
//! A desktop font without, say, a semibold face would then show part of the
//! island in another font. These pick the nearest weight the font has instead.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use cosmic::iced::Font;
use cosmic::iced::advanced::graphics::text::{cosmic_text, font_system};
use cosmic::iced::font::{Family, Weight};

pub fn default() -> Font {
    with_weight(Weight::Normal)
}

pub fn semibold() -> Font {
    with_weight(Weight::Semibold)
}

pub fn bold() -> Font {
    with_weight(Weight::Bold)
}

fn with_weight(wanted: Weight) -> Font {
    let font = Font {
        weight: wanted,
        ..cosmic::font::default()
    };
    let Family::Name(family) = font.family else {
        return font;
    };
    // Faces only change when fonts are installed, so remember the answer.
    static CHOSEN: LazyLock<Mutex<HashMap<(&'static str, u16), Weight>>> =
        LazyLock::new(Mutex::default);
    let key = (family, number(wanted));
    if let Some(weight) = CHOSEN.lock().ok().and_then(|c| c.get(&key).copied()) {
        return Font { weight, ..font };
    }
    let weight = available(family, number(wanted)).map_or(wanted, weight_of);
    if let Ok(mut chosen) = CHOSEN.lock() {
        chosen.insert(key, weight);
    }
    Font { weight, ..font }
}

/// The weight of `family` nearest to `wanted`, if the family is installed.
fn available(family: &str, wanted: u16) -> Option<u16> {
    let system = font_system().read().ok()?;
    let db = system.db();
    let mut weights = Vec::new();
    for face in db.faces() {
        if face.style != cosmic_text::fontdb::Style::Normal
            || !face
                .families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(family))
        {
            continue;
        }
        let range = db
            .with_face_data(face.id, |data, index| {
                use cosmic_text::skrifa::MetadataProvider;
                let font = cosmic_text::skrifa::FontRef::from_index(data, index).ok()?;
                let axis = font
                    .axes()
                    .get_by_tag(cosmic_text::skrifa::Tag::new(b"wght"))?;
                Some((axis.min_value() as u16, axis.max_value() as u16))
            })
            .flatten();
        match range {
            Some((min, max)) if (min..=max).contains(&wanted) => return Some(wanted),
            Some((min, max)) => weights.extend([min, max]),
            None => weights.push(face.weight.0),
        }
    }
    nearest(&weights, wanted)
}

/// The closest of `weights` to `wanted`; on a tie the heavier one for bold
/// weights and the lighter one for light weights, as CSS does.
fn nearest(weights: &[u16], wanted: u16) -> Option<u16> {
    weights.iter().copied().min_by_key(|&w| {
        let toward = if wanted >= 500 {
            w < wanted
        } else {
            w > wanted
        };
        (w.abs_diff(wanted), toward)
    })
}

fn number(weight: Weight) -> u16 {
    match weight {
        Weight::Thin => 100,
        Weight::ExtraLight => 200,
        Weight::Light => 300,
        Weight::Normal => 400,
        Weight::Medium => 500,
        Weight::Semibold => 600,
        Weight::Bold => 700,
        Weight::ExtraBold => 800,
        Weight::Black => 900,
    }
}

fn weight_of(number: u16) -> Weight {
    match number {
        0..=149 => Weight::Thin,
        150..=249 => Weight::ExtraLight,
        250..=349 => Weight::Light,
        350..=449 => Weight::Normal,
        450..=549 => Weight::Medium,
        550..=649 => Weight::Semibold,
        650..=749 => Weight::Bold,
        750..=849 => Weight::ExtraBold,
        _ => Weight::Black,
    }
}

use std::borrow::Cow;

use cosmic::widget::Text;

macro_rules! styles {
    ($($name:ident => $weight:ident),* $(,)?) => {$(
        /// libcosmic's text style of the same name, in a weight the interface font has.
        pub fn $name<'a>(text: impl Into<Cow<'a, str>> + 'a) -> Text<'a, cosmic::Theme> {
            cosmic::widget::text::$name(text).font($weight())
        }
    )*};
}

styles! {
    text => default,
    body => default,
    caption => default,
    heading => bold,
    title1 => semibold,
    title2 => semibold,
    title3 => bold,
    title4 => bold,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semibold_without_a_semibold_face_takes_bold() {
        assert_eq!(nearest(&[400, 700], 600), Some(700));
    }

    #[test]
    fn ties_go_heavier_for_bold_and_lighter_for_light() {
        assert_eq!(nearest(&[500, 700], 600), Some(700));
        assert_eq!(nearest(&[300, 500], 400), Some(300));
    }

    #[test]
    fn no_faces_no_weight() {
        assert_eq!(nearest(&[], 400), None);
    }
}
