//! Portuguese is the only locale. The build turns the catalog into `tr!`
//! patterns so a missing key is a compile error, with no runtime lookup.
include!(concat!(env!("OUT_DIR"), "/messages.rs"));

pub fn people_count(count: usize) -> String {
    match count {
        0 => tr!(people.title).into(),
        1 => tr!(people.alone).into(),
        _ => tr!(people.count, count = count),
    }
}

pub fn source_range(screen: bool, first: usize, last: usize, count: usize) -> String {
    match (count, screen) {
        (0, _) => tr!(picker.no_results).into(),
        (1, true) => tr!(picker.one_screen).into(),
        (1, false) => tr!(picker.one_window).into(),
        (_, true) => tr!(
            picker.screen_range,
            first = first,
            last = last,
            count = count
        ),
        (_, false) => tr!(
            picker.window_range,
            first = first,
            last = last,
            count = count
        ),
    }
}

pub fn app_count(count: usize) -> String {
    if count == 1 {
        tr!(picker.one_app).into()
    } else {
        tr!(picker.app_count, count = count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_ranges_use_portuguese_forms() {
        assert_eq!(people_count(0), "Pessoas");
        assert_eq!(people_count(1), "Só você aqui");
        assert_eq!(people_count(3), "3 pessoas");
        assert_eq!(app_count(0), "0 aplicativos");
        assert_eq!(app_count(1), "1 aplicativo");
        assert_eq!(app_count(2), "2 aplicativos");
        assert_eq!(source_range(true, 1, 0, 0), "0 fontes");
        assert_eq!(source_range(true, 1, 1, 1), "1 tela");
        assert_eq!(source_range(false, 1, 1, 1), "1 janela");
        assert_eq!(source_range(true, 7, 9, 9), "7–9 de 9 telas");
        assert_eq!(source_range(false, 1, 6, 12), "1–6 de 12 janelas");
    }

    #[test]
    fn formatted_values_are_literal_even_when_they_contain_placeholders() {
        assert_eq!(
            tr!(picker.audio_from, app = "Vídeo {app}"),
            "áudio de Vídeo {app}"
        );
    }
}
