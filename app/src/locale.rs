//! Portuguese is the only locale. The build turns the catalog into `tr!`
//! patterns so a missing key is a compile error, with no runtime lookup.
include!(concat!(env!("OUT_DIR"), "/messages.rs"));

use telinha_shared::{CODE_LENGTH, CodeError, GuestNameError, MAX_GUEST_NAME_CHARS};

pub fn code_error(error: CodeError) -> String {
    match error {
        CodeError::Length => tr!(home.code_length, length = CODE_LENGTH),
        CodeError::Character => tr!(home.code_character).into(),
        CodeError::Link => tr!(home.invalid_link).into(),
    }
}

pub fn guest_name(input: &str) -> Result<String, String> {
    telinha_shared::validate_guest_name(input)
        .map(str::to_owned)
        .map_err(|error| match error {
            GuestNameError::ControlCharacter => tr!(guest.control_character).into(),
            GuestNameError::Empty => tr!(guest.empty).into(),
            GuestNameError::TooLong => tr!(guest.too_long, max = MAX_GUEST_NAME_CHARS),
        })
}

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
    fn validation_messages_use_the_shared_limits() {
        assert_eq!(guest_name("  João  ").unwrap(), "João");
        assert_eq!(
            guest_name(" ").unwrap_err(),
            "Informe seu nome para entrar."
        );
        assert_eq!(
            guest_name("A\nB").unwrap_err(),
            "O nome não pode conter quebras de linha ou caracteres de controle."
        );
        assert_eq!(
            guest_name(&"á".repeat(MAX_GUEST_NAME_CHARS + 1)).unwrap_err(),
            format!("Use um nome com até {MAX_GUEST_NAME_CHARS} caracteres.")
        );
        assert_eq!(
            code_error(CodeError::Length),
            format!("O código tem {CODE_LENGTH} caracteres. Confira se copiou tudo.")
        );
    }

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
