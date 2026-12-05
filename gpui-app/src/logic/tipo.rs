//! `tipo:<cat>` in the search text: a click on the legend toggles it (src/categories.ts).
use super::cats::category;

/// Whether the text filters by this category (`tipo:<cat>`, any case).
pub fn has_tipo(text: &str, id: u8) -> bool {
    let token = token(id);
    text.split_whitespace().any(|w| w.to_lowercase() == token)
}

fn token(id: u8) -> String {
    format!("tipo:{}", category(id).query)
}

/// Adds `tipo:<cat>` to a search text, or takes it out when it is already there.
pub fn toggle_tipo(text: &str, id: u8) -> String {
    let token = token(id);
    let words = text.split_whitespace();
    if has_tipo(text, id) {
        words.filter(|w| w.to_lowercase() != token).collect::<Vec<_>>().join(" ")
    } else {
        words.chain(std::iter::once(token.as_str())).collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_adds_the_category_and_a_second_click_takes_it_out() {
        assert_eq!(toggle_tipo("", 0), "tipo:video");
        assert_eq!(toggle_tipo("foto  ", 1), "foto tipo:imagenes");
        assert_eq!(toggle_tipo("foto tipo:imagenes >1mb", 1), "foto >1mb");
    }

    #[test]
    fn has_finds_the_token_any_case() {
        assert!(has_tipo("foto TIPO:Imagenes", 1));
        assert!(!has_tipo("foto tipo:imagenesx", 1));
    }
}
