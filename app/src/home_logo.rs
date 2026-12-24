use chrono::{Datelike, Local, NaiveDate};
use gpui::{prelude::*, *};
use std::time::Duration;

pub fn holiday_today() -> bool {
    christmas(Local::now().date_naive())
}

fn christmas(date: NaiveDate) -> bool {
    date.month() == 12 && matches!(date.day(), 24 | 25)
}

fn hat(width: f32, left: f32, top: f32) -> impl IntoElement {
    // GPUI can interpret a bare file name as a URI. This asset is local.
    img(ImageSource::Resource(Resource::Embedded(
        "holiday-hat.svg".into(),
    )))
    .absolute()
    .left(px(left))
    .top(px(top))
    .w(px(width))
    .h(px(width * 88. / 120.))
}

pub fn wordmark(width: f32, holiday: bool) -> impl IntoElement {
    div()
        .relative()
        .flex_shrink_0()
        .w(px(width))
        .h(px(width * 100. / 336.))
        .child(
            svg()
                .path("logo.svg")
                .size_full()
                .text_color(rgb(super::ui::FG)),
        )
        .when(holiday, |mark| {
            mark.child(hat(width * 0.31, -width * 0.058, -width * 0.13))
        })
}

// Keep the outline and screen geometry of icon.svg. A single power-on
// avoids a looping flash or showing a false live signal on the home screen.
pub fn home_logo(size: f32, holiday: bool) -> impl IntoElement {
    let scale = size / 96.;
    let case = div()
        .relative()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(22. * scale))
        .bg(rgb(0x1B1C1F))
        .child(
            div()
                .absolute()
                .left(px(41. * scale))
                .top(px(56. * scale))
                .w(px(14. * scale))
                .h(px(20. * scale))
                .bg(rgb(0xF2F2F0)),
        )
        .with_animation(
            "home-logo-power",
            Animation::new(Duration::from_millis(320)),
            move |logo, progress| {
                let height = 27. * scale * ease_in_out(progress);
                logo.child(
                    div()
                        .absolute()
                        .left(px(26. * scale))
                        .top(px(34.5 * scale - height / 2.))
                        .w(px(44. * scale))
                        .h(px(height))
                        .rounded(px((5. * scale).min(height / 2.)))
                        .bg(rgb(0xF2F2F0)),
                )
            },
        );
    div()
        .relative()
        .flex_shrink_0()
        .size(px(size))
        .child(case)
        .when(holiday, |logo| {
            // The brim rests on the right corner, with the pom-pom just outside.
            logo.child(hat(size * 0.86, size * 0.30, -size * 0.435))
        })
}

#[cfg(test)]
mod tests {
    use super::christmas;
    use chrono::NaiveDate;

    #[test]
    fn hat_is_only_for_christmas_eve_and_christmas_day() {
        for year in [2026, 2027] {
            for (month, day, show) in [
                (11, 24, false),
                (12, 23, false),
                (12, 24, true),
                (12, 25, true),
                (12, 26, false),
                (1, 1, false),
            ] {
                assert_eq!(
                    christmas(NaiveDate::from_ymd_opt(year, month, day).unwrap()),
                    show
                );
            }
        }
    }
}
