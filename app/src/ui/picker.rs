use super::*;
use livekit::webrtc::desktop_capturer::DesktopCaptureSourceType as Kind;

pub(super) fn source_kind(screen: bool) -> Kind {
    if screen { Kind::Screen } else { Kind::Window }
}

// Never infer consent from the order returned by the OS. The only implicit
// choice is a portal placeholder, which itself opens a native chooser.
pub(super) fn review_source(
    previous: Option<&Source>,
    sources: &[Source],
    system: bool,
) -> Option<usize> {
    if system {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        return sources
            .iter()
            .position(|source| source.id.is_none() && source.kind == Kind::Generic);
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        return None;
    }
    let previous = previous?;
    let id = previous.id?;
    sources
        .iter()
        .position(|source| source.id == Some(id) && source.kind == previous.kind)
}

fn source_icon(kind: Kind) -> &'static str {
    if kind == Kind::Screen {
        "icons/monitor.svg"
    } else {
        "icons/window.svg"
    }
}

fn section_title(title: &'static str) -> Div {
    div()
        .text_size(px(15.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

fn check_mark(selected: bool) -> Div {
    div()
        .size(px(17.))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(rgb(if selected { FG } else { CONTROL_LINE }))
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |mark| {
            mark.bg(rgb(FG)).child(icon("icons/check.svg", 13., SUNK))
        })
}

impl Telinha {
    pub(super) fn cancel_picker(&mut self, cx: &mut Context<Self>) {
        if self.starting {
            let _ = self.backend.commands.send(Command::CancelShare);
            self.starting = false;
        }
        self.close_source_picker(cx);
        cx.notify();
    }

    pub(super) fn back_to_sources(&mut self, cx: &mut Context<Self>) {
        if self.starting {
            return;
        }
        self.audio_apps_open = false;
        self.selected_source = None;
        cx.notify();
    }

    pub(super) fn can_share(&self) -> bool {
        self.picker
            && !self.loading_sources
            && !self.starting
            && !self.reconnecting
            && !self.audio_apps_open
            && self
                .selected_source
                .is_some_and(|index| index < self.sources.len())
            && self.audio_selection_ready()
    }

    pub(super) fn quality_choices(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let current = if self.picker {
            self.picker_quality
        } else {
            self.quality
        };
        let profiles: [(Quality, SharedString); 4] = [
            (Quality::FullHd30, tr!(picker.low_cpu).into()),
            (Quality::FullHd60, tr!(picker.smooth).into()),
            (Quality::Hd60, tr!(picker.low_data).into()),
            (
                Quality::QuadHd30,
                tr!(picker.small_room, max = Quality::MAX_QUAD_HD_CONNECTIONS).into(),
            ),
        ];
        let mut choices = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(section_title(tr!(picker.quality)));
        let columns = if self.picker { 2 } else { 1 };
        for (row, profiles) in profiles.chunks(columns).enumerate() {
            let mut line = div().flex().flex_shrink_0().gap_2();
            for (column, (profile, note)) in profiles.iter().enumerate() {
                let quality = *profile;
                let selected = current == quality;
                let available = quality.for_room(self.room_connections) == quality;
                let enabled = available && !self.starting;
                let description = if available {
                    note.clone()
                } else {
                    tr!(picker.quality_limit, max = Quality::MAX_QUAD_HD_CONNECTIONS).into()
                };
                line = line.child(
                    div()
                        .id(("quality", row * columns + column))
                        .flex_1()
                        .min_w_0()
                        .h(px(if compact { 54. } else { 60. }))
                        .px_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(if selected {
                            FG
                        } else if available {
                            CONTROL_LINE
                        } else {
                            LINE
                        }))
                        .bg(rgb(if selected { PANEL } else { SUNK }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(check_mark(selected))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_sm()
                                        .line_height(px(18.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(if available { FG } else { MUTED }))
                                        .child(quality.label()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(rgb(if available { MUTED } else { WARN }))
                                        .child(description),
                                ),
                        )
                        .when(enabled, |option| {
                            option
                                .map(keyboard_control)
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(PANEL)).border_color(rgb(FG)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_quality(quality, cx)
                                }))
                        }),
                );
            }
            choices = choices.child(line);
        }
        choices
    }

    pub(super) fn picker(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let compact =
            window.viewport_size().width < px(1040.) || window.viewport_size().height < px(680.);
        let padding = ((f32::from(window.viewport_size().width) - 1100.) / 2.).max(if compact {
            20.
        } else {
            32.
        });
        let system = crate::capture::uses_system_picker();
        let selected = self
            .selected_source
            .and_then(|index| self.sources.get(index).map(|source| (index, source)));
        let review = selected.is_some();
        let title = match (review, system, self.publishing.is_some()) {
            (true, false, true) => tr!(picker.review_switch),
            (true, false, false) => tr!(picker.review),
            (_, true, true) => tr!(picker.switch),
            (_, true, false) => tr!(stage.share),
            (_, false, true) => tr!(picker.switch_title),
            (_, false, false) => tr!(picker.title),
        };
        let header = div()
            .h(px(if compact { 62. } else { 76. }))
            .px(px(padding))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when(!system, |row| {
                row.child(div().text_sm().text_color(rgb(MUTED)).child(if review {
                    tr!(picker.step_settings)
                } else {
                    tr!(picker.step_source)
                }))
            });

        let mut picker = div()
            .track_focus(&self.picker_focus)
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header);
        if let Some((index, source)) = selected {
            let side_width = if compact { 352. } else { 392. };
            let mut settings = div()
                .id("sharing-settings")
                .overflow_y_scroll()
                .track_scroll(&self.settings_list.scroll)
                .w(px(side_width))
                .flex_shrink_0()
                .min_h_0()
                .px_1()
                .py_1()
                .flex()
                .flex_col()
                .gap(px(if compact { 10. } else { 16. }))
                .child(
                    self.settings_list
                        .row(0, cx)
                        .child(self.quality_choices(compact, cx)),
                );
            if cfg!(target_os = "windows") {
                settings = settings.child(
                    self.settings_list
                        .row(1, cx)
                        .child(self.audio_options(compact, cx)),
                );
            } else {
                settings = settings.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon("icons/mute.svg", 18., MUTED))
                                .child(section_title(tr!(picker.video_only))),
                        )
                        .child(
                            div()
                                .text_sm()
                                .line_height(px(21.))
                                .whitespace_normal()
                                .text_color(rgb(MUTED))
                                .child(tr!(picker.video_only_help)),
                        ),
                );
            }
            picker = picker
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .px(px(padding))
                        .pb_4()
                        .flex()
                        .gap(px(if compact { 20. } else { 32. }))
                        .child(self.review_preview(index, source, system, cx))
                        .child(settings),
                )
                .child(self.review_footer(padding, system, cx));
            if self.audio_apps_open && cfg!(target_os = "windows") {
                let menu = self.audio_app_menu(
                    compact,
                    side_width + padding + 16.,
                    if compact { 52. } else { 76. },
                    cx,
                );
                picker = picker.child(deferred(menu).with_priority(3));
            }
        } else {
            picker = picker.child(self.source_browser(padding, compact, system, cx));
        }
        picker.into_any_element()
    }

    fn source_browser(
        &self,
        padding: f32,
        compact: bool,
        system: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let kind = source_kind(self.source_tab_screen);
        let choices: Vec<_> = self
            .sources
            .iter()
            .enumerate()
            .filter(|(_, source)| source.kind == kind)
            .collect();
        let columns = 3;
        let page_size = columns * 2;
        let pages = choices.len().div_ceil(page_size).max(1);
        let page = self.source_page.min(pages - 1);
        let disabled = self.starting || self.loading_sources;
        let mut browser = div().flex_1().min_h_0().flex().flex_col();
        if !system {
            let mut tabs = div().flex().items_center().gap_2();
            for (screen, label) in [(false, tr!(picker.windows)), (true, tr!(picker.screens))] {
                let selected = screen == self.source_tab_screen;
                let count = self
                    .sources
                    .iter()
                    .filter(|s| s.kind == source_kind(screen))
                    .count();
                let color = if selected { SUNK } else { FG };
                tabs = tabs.child(
                    div()
                        .id(("source-tab", usize::from(screen)))
                        .h(px(40.))
                        .px_4()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(if selected { FG } else { CONTROL_LINE }))
                        .bg(rgb(if selected { FG } else { BG }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(color))
                        .child(icon(source_icon(source_kind(screen)), 17., color))
                        .child(label)
                        .when(!self.loading_sources, |tab| tab.child(count.to_string()))
                        .when(!disabled, |tab| {
                            tab.map(keyboard_control)
                                .cursor_pointer()
                                .hover(|style| style.border_color(rgb(FG)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.source_tab_screen != screen {
                                        this.source_tab_screen = screen;
                                        this.source_page = 0;
                                        cx.notify();
                                    }
                                }))
                        }),
                );
            }
            browser = browser.child(
                div()
                    .px(px(padding))
                    .pb_4()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(tabs)
                    .child(self.refresh_sources_button(disabled, cx)),
            );
        }
        let mut grid = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .mx(px(padding))
            .mb_4()
            .flex()
            .flex_col()
            .gap_3();
        if self.loading_sources || choices.is_empty() {
            grid = grid.child(
                div()
                    .flex_1()
                    .rounded(px(12.))
                    .bg(rgb(SUNK))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .text_color(rgb(MUTED))
                    .child(icon(source_icon(kind), 32., MUTED))
                    .child(if self.loading_sources {
                        tr!(picker.loading_sources)
                    } else if system {
                        tr!(picker.system_failed)
                    } else if self.source_tab_screen {
                        tr!(picker.no_screens)
                    } else {
                        tr!(picker.no_sources)
                    })
                    .when(system && !self.loading_sources, |well| {
                        well.child(self.refresh_sources_button(false, cx))
                    }),
            );
        } else {
            for row in 0..2 {
                let mut line = div().flex_1().min_h_0().min_w_0().flex().gap_3();
                for col in 0..columns {
                    line = if let Some((index, source)) =
                        choices.get(page * page_size + row * columns + col)
                    {
                        line.child(self.source_card(*index, source, compact, cx))
                    } else {
                        line.child(div().flex_1().min_w_0())
                    };
                }
                grid = grid.child(line);
            }
        }
        let footer = self
            .picker_footer(padding)
            .when(!system && !self.loading_sources, |row| {
                row.child(div().text_sm().text_color(rgb(MUTED)).child(
                    crate::locale::source_range(
                        self.source_tab_screen,
                        page * page_size + 1,
                        ((page + 1) * page_size).min(choices.len()),
                        choices.len(),
                    ),
                ))
                .when(pages > 1, |row| {
                    row.child(self.source_page_button(false, page, pages, cx))
                        .child(div().text_sm().child(format!("{} / {pages}", page + 1)))
                        .child(self.source_page_button(true, page, pages, cx))
                })
            })
            .child(div().flex_1())
            .child(self.cancel_button(cx));
        browser.child(grid).child(footer)
    }

    fn refresh_sources_button(&self, disabled: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        button_with_icon("refresh", tr!(common.refresh), "icons/refresh.svg", false)
            .when(disabled, disabled_button)
            .when(!disabled, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.choose_source(cx)))
            })
    }

    fn source_card(
        &self,
        index: usize,
        source: &Source,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let request = self.source_request;
        div()
            .id(("source", index))
            .map(keyboard_control)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(CONTROL_LINE))
            .bg(rgb(SUNK))
            .overflow_hidden()
            .cursor_pointer()
            .hover(|card| card.bg(rgb(PANEL)).border_color(rgb(FG)))
            .child(self.preview(index, source))
            .child(
                div()
                    .h(px(if compact { 38. } else { 46. }))
                    .flex_shrink_0()
                    .min_w_0()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(source_icon(source.kind), 17., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .child(source.name.clone()),
                    )
                    .child(icon("icons/next.svg", 16., MUTED)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.starting
                    || this.loading_sources
                    || this.source_request != request
                    || !this.picker
                {
                    return;
                }
                this.selected_source = Some(index);
                this.error = None;
                this.update_audio_for_source();
                window.focus(&this.picker_focus);
                cx.notify();
            }))
    }

    fn preview(&self, index: usize, source: &Source) -> Div {
        let well = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .when(self.selected_source == Some(index), |well| {
                well.rounded(px(12.))
            })
            .overflow_hidden()
            .bg(rgb(STAGE))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2();
        if let Some(image) = self.source_previews.get(&index) {
            well.child(
                img(image.clone())
                    .size_full()
                    .when(self.selected_source == Some(index), |image| {
                        image.rounded(px(12.))
                    })
                    .object_fit(ObjectFit::Contain),
            )
        } else {
            let unavailable = self.source_preview_done.contains(&index) || self.starting;
            // On X11 every item lacks a thumbnail. Give the full explanation
            // once on review instead of repeating an error across the grid.
            well.child(icon(source_icon(source.kind), 30., MUTED)).when(
                !unavailable || self.selected_source == Some(index),
                |well| {
                    well.child(div().text_size(px(13.)).text_color(rgb(MUTED)).child(
                        if unavailable {
                            tr!(picker.unavailable)
                        } else {
                            tr!(picker.loading)
                        },
                    ))
                },
            )
        }
    }

    fn review_preview(
        &self,
        index: usize,
        source: &Source,
        system: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let column = div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_3();
        if system {
            return column.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(12.))
                    .bg(rgb(STAGE))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .p_5()
                    .child(icon("icons/window.svg", 48., FG))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_center()
                            .child(tr!(picker.system_title)),
                    )
                    .child(
                        div()
                            .max_w(px(360.))
                            .text_sm()
                            .line_height(px(22.))
                            .text_center()
                            .text_color(rgb(MUTED))
                            .child(tr!(picker.system_help)),
                    ),
            );
        }
        column
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(12.))
                    .overflow_hidden()
                    .flex()
                    .child(self.preview(index, source)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon(source_icon(source.kind), 20., FG))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_normal()
                            .line_height(px(20.))
                            .line_clamp(2)
                            .child(source.name.clone()),
                    )
                    .child(
                        button("back-to-sources", tr!(picker.change_source), false)
                            .when(self.starting, disabled_button)
                            .when(!self.starting, |button| {
                                button.on_click(
                                    cx.listener(|this, _, _, cx| this.back_to_sources(cx)),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .line_height(px(20.))
                    .whitespace_normal()
                    .text_color(rgb(if source.kind == Kind::Screen {
                        WARN
                    } else {
                        MUTED
                    }))
                    .child(if source.kind == Kind::Screen {
                        tr!(picker.entire_screen)
                    } else {
                        tr!(picker.one_window_only)
                    }),
            )
    }

    fn picker_footer(&self, padding: f32) -> Div {
        div()
            .h(px(76.))
            .flex_shrink_0()
            .px(px(padding))
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .flex()
            .items_center()
            .gap_3()
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        quiet_button("cancel-picker", tr!(common.cancel))
            .on_click(cx.listener(|this, _, _, cx| this.cancel_picker(cx)))
    }

    fn review_footer(&self, padding: f32, system: bool, cx: &mut Context<Self>) -> Div {
        let ready = self.can_share();
        let audio = if self.audio_selection == audio_selection::Selection::Off
            || !cfg!(target_os = "windows")
        {
            tr!(picker.silent).to_owned()
        } else if self.audio_selection == audio_selection::Selection::Desktop {
            tr!(picker.desktop_sound).to_owned()
        } else if let Some(application) = self.selected_audio_application() {
            tr!(picker.audio_from, app = application.name)
        } else {
            tr!(picker.select_audio).to_owned()
        };
        let action = if self.starting {
            tr!(picker.preparing)
        } else if system {
            tr!(picker.choose_system)
        } else if self.publishing.is_some() {
            tr!(picker.switch)
        } else {
            tr!(picker.start)
        };
        self.picker_footer(padding)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(if self.publishing.is_some() {
                                tr!(picker.switch_help)
                            } else if system {
                                tr!(picker.system_hint)
                            } else {
                                tr!(picker.review_help)
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(if self.audio_selection_ready() {
                                MUTED
                            } else {
                                WARN
                            }))
                            .truncate()
                            .child(format!("{} · {audio}", self.picker_quality.label())),
                    ),
            )
            .child(self.cancel_button(cx))
            .child(
                button_with_icon(
                    "start",
                    action,
                    if system {
                        "icons/window.svg"
                    } else {
                        "icons/share.svg"
                    },
                    true,
                )
                .h(px(44.))
                .when(!ready, disabled_button)
                .when(ready, |button| {
                    button.on_click(cx.listener(|this, _, _, cx| this.share(cx)))
                }),
            )
    }

    fn source_page_button(
        &self,
        next: bool,
        page: usize,
        pages: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let disabled = self.starting
            || self.loading_sources
            || if next { page + 1 >= pages } else { page == 0 };
        button(
            ("source-page", usize::from(next)),
            if next {
                tr!(gallery.next)
            } else {
                tr!(gallery.previous)
            },
            false,
        )
        .h(px(36.))
        .px_3()
        .when(disabled, disabled_button)
        .when(!disabled, |button| {
            button.on_click(cx.listener(move |this, _, _, cx| {
                this.source_page = if next { page + 1 } else { page - 1 };
                cx.notify();
            }))
        })
    }

    fn audio_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        use audio_selection::Selection;
        let disabled = self.starting || self.loading_sources;
        let can_follow = self
            .selected_source
            .and_then(|i| self.sources.get(i))
            .is_some_and(|source| {
                source.supports_audio()
                    && self
                        .audio_sources
                        .iter()
                        .any(|app| Some(app.window_id) == source.id)
            });
        let modes = [
            (Selection::FollowWindow, tr!(picker.follow_window)),
            (Selection::Application(None), tr!(picker.other_app)),
            (Selection::Desktop, tr!(picker.desktop)),
            (Selection::Off, tr!(picker.mute)),
        ];
        let other = matches!(self.audio_selection, Selection::Application(_));
        let mut options = div()
            .flex_shrink_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(section_title(tr!(picker.audio_source)));
        for pair in modes.chunks(2) {
            let mut line = div().flex().gap_2();
            for &(mode, label) in pair {
                let unavailable = mode == Selection::FollowWindow && !can_follow;
                let selected = !unavailable
                    && (self.audio_selection == mode
                        || (other && mode == Selection::Application(None)));
                let enabled = !disabled && !unavailable;
                line = line.child(
                    div()
                        .id(label)
                        .flex_1()
                        .h(px(if compact { 36. } else { 40. }))
                        .px_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(if selected {
                            FG
                        } else if unavailable {
                            LINE
                        } else {
                            CONTROL_LINE
                        }))
                        .bg(rgb(if selected { PANEL } else { SUNK }))
                        .text_color(rgb(if unavailable { MUTED } else { FG }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(check_mark(selected))
                        .child(label)
                        .when(enabled, |button| {
                            button
                                .map(keyboard_control)
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(PANEL)).border_color(rgb(FG)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if mode == Selection::Application(None) {
                                        // Browsing applications is reversible. Only a click
                                        // on a result commits a different audio source.
                                        this.open_audio_apps(window, cx);
                                    } else {
                                        this.audio_selection_warning = None;
                                        this.audio_selection = mode;
                                        this.audio_apps_open = false;
                                    }
                                    cx.notify();
                                }))
                        }),
                );
            }
            options = options.child(line);
        }
        if other {
            let label = self
                .selected_audio_application()
                .map(|a| a.name.clone())
                .unwrap_or_else(|| tr!(picker.choose_app).to_owned());
            options = options.child(
                standard_button("audio-selected-app", false)
                    .w_full()
                    .px_3()
                    .min_w_0()
                    .child(icon("icons/window.svg", 16., MUTED))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(icon("icons/chevron.svg", 16., MUTED))
                    .when(disabled, disabled_button)
                    .when(!disabled, |button| {
                        button
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.audio_apps_open {
                                    this.audio_apps_open = false;
                                } else {
                                    this.open_audio_apps(window, cx);
                                }
                                cx.notify();
                            }))
                    }),
            );
        }
        let help = self
            .audio_selection_warning
            .unwrap_or(match self.audio_selection {
                Selection::Off => tr!(picker.muted_help),
                Selection::Desktop => tr!(picker.desktop_help),
                Selection::FollowWindow if !can_follow => tr!(picker.no_window_audio),
                Selection::FollowWindow => tr!(picker.window_help),
                Selection::Application(_) => tr!(picker.app_help),
            });
        options.child(
            div()
                .text_size(px(13.))
                .line_height(px(18.))
                .whitespace_normal()
                .text_color(rgb(if self.audio_selection_ready() {
                    MUTED
                } else {
                    WARN
                }))
                .child(help),
        )
    }

    fn open_audio_apps(&mut self, window: &mut Window, cx: &App) {
        self.participants_open = false;
        self.account_menu_open = false;
        self.audio_search.clear();
        self.audio_select_all = false;
        self.audio_app_page = 0;
        self.audio_apps_open = true;
        self.focus_popover(window, cx);
    }

    pub(super) fn audio_search_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let command = key.modifiers.control || key.modifiers.platform;
        let text = match (command, key.key.as_str()) {
            (true, "a") => {
                self.audio_select_all = !self.audio_search.is_empty();
                cx.notify();
                return;
            }
            (true, "v") => cx.read_from_clipboard().and_then(|item| item.text()),
            (true, _) => return,
            (_, "backspace" | "delete") => {
                if !self.audio_select_all {
                    self.audio_search.pop();
                }
                Some(String::new())
            }
            (_, "space") => Some(" ".to_owned()),
            _ => key.key_char.clone(),
        };
        let Some(text) = text else {
            return;
        };
        if self.audio_select_all {
            self.audio_search.clear();
            self.audio_select_all = false;
        }
        let remaining = 80usize.saturating_sub(self.audio_search.chars().count());
        self.audio_search
            .extend(text.chars().filter(|c| !c.is_control()).take(remaining));
        self.audio_app_page = 0;
        cx.notify();
    }

    fn audio_app_menu(
        &self,
        compact: bool,
        right: f32,
        top: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use audio_selection::Selection;
        let query = self.audio_search.to_lowercase();
        let choices: Vec<_> = self
            .audio_sources
            .iter()
            .enumerate()
            .filter(|(_, app)| !self.loading_sources && app.name.to_lowercase().contains(&query))
            .collect();
        let pages = choices.len().div_ceil(4).max(1);
        let page = self.audio_app_page.min(pages - 1);
        let mut applications = div()
            .h(px(if compact { 158. } else { 174. }))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(2.));
        if choices.is_empty() {
            applications = applications.child(div().p_3().text_sm().text_color(rgb(MUTED)).child(
                if self.loading_sources {
                    tr!(picker.loading)
                } else if self.audio_sources.is_empty() {
                    tr!(picker.open_app)
                } else {
                    tr!(picker.no_apps)
                },
            ));
        }
        for (index, application) in choices.iter().skip(page * 4).take(4) {
            let key = audio_application_key(application);
            let selected = self.audio_selection == Selection::Application(Some(key));
            applications = applications.child(
                div()
                    .id(("audio-app", *index))
                    .map(keyboard_control)
                    .h(px(if compact { 38. } else { 42. }))
                    .flex_shrink_0()
                    .min_w_0()
                    .px_2()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(selected, |item| item.bg(rgb(PANEL)))
                    .hover(|style| style.bg(rgb(PANEL)))
                    .child(icon("icons/window.svg", 17., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .child(application.name.clone()),
                    )
                    .when(selected, |item| {
                        item.child(icon("icons/check.svg", 13., FG))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.starting || this.loading_sources {
                            return;
                        }
                        if this
                            .audio_sources
                            .iter()
                            .any(|app| audio_application_key(app) == key)
                        {
                            this.audio_selection = Selection::Application(Some(key));
                            this.audio_selection_warning = None;
                            this.audio_apps_open = false;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut pagination = div()
            .h(px(36.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .child(
                self.refresh_sources_button(self.loading_sources, cx)
                    .h(px(36.))
                    .px_2(),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child(crate::locale::app_count(choices.len())),
            );
        let mut arrows = div().flex().items_center().gap_2();
        for next in [false, true] {
            let disabled = if next { page + 1 >= pages } else { page == 0 };
            arrows = arrows.child(
                standard_button(("audio-page", usize::from(next)), false)
                    .size(px(36.))
                    .px_0()
                    .when(disabled, disabled_button)
                    .child(icon(
                        if next {
                            "icons/next.svg"
                        } else {
                            "icons/previous.svg"
                        },
                        16.,
                        FG,
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !disabled {
                            this.audio_app_page = if next { page + 1 } else { page - 1 };
                            cx.notify();
                        }
                    })),
            );
        }
        pagination = pagination.child(arrows);
        div()
            .id("audio-app-popover")
            .track_focus(&self.popover_focus)
            .occlude()
            .absolute()
            .right(px(right))
            .top(px(top))
            .w(px(if compact { 344. } else { 376. }))
            .p_3()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(CONTROL_LINE))
            .bg(rgb(BG))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title(tr!(picker.audio_title)))
                    .child(
                        quiet_button("close-audio-apps", tr!(common.close))
                            .h(px(32.))
                            .px_2()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.audio_apps_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("audio-search")
                    .track_focus(&self.entry_focus)
                    .focus(focus_style)
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.audio_select_all = false;
                            window.focus(&this.entry_focus);
                            cx.notify();
                        }),
                    )
                    .h(px(38.))
                    .flex_shrink_0()
                    .px_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(CONTROL_LINE))
                    .bg(rgb(SUNK))
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(icon("icons/search.svg", 16., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .text_color(rgb(if self.audio_search.is_empty() {
                                MUTED
                            } else {
                                FG
                            }))
                            .when(self.audio_select_all, |text| {
                                text.bg(rgb(FOCUS)).text_color(rgb(STAGE))
                            })
                            .child(if self.audio_search.is_empty() {
                                tr!(picker.search).into()
                            } else {
                                self.audio_search.clone()
                            }),
                    ),
            )
            .child(applications)
            .child(pagination)
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child(tr!(picker.excludes)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Source, review_source};

    fn source(id: u64, kind: Kind) -> Source {
        Source {
            id: Some(id),
            name: "Telinha".into(),
            kind,
        }
    }

    #[test]
    fn a_source_list_never_selects_a_real_window_or_screen_on_its_own() {
        let choices = [source(1, Kind::Window), source(2, Kind::Screen)];
        assert_eq!(review_source(None, &choices, false), None);
        assert_eq!(review_source(None, &choices, true), None);
        assert_eq!(review_source(None, &choices[1..], false), None);
    }

    #[test]
    fn refreshing_cannot_silently_switch_the_source() {
        let selected = source(2, Kind::Window);
        let choices = [
            source(2, Kind::Screen),
            source(1, Kind::Window),
            source(2, Kind::Window),
        ];
        assert_eq!(review_source(Some(&selected), &choices, false), Some(2));
        assert_eq!(review_source(Some(&selected), &choices[..2], false), None);
        assert_eq!(review_source(Some(&selected), &[], false), None);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn native_sharing_still_requires_the_system_chooser() {
        let portal = Source {
            id: None,
            name: String::new(),
            kind: Kind::Generic,
        };
        let choices = [source(2, Kind::Window), portal];
        assert_eq!(review_source(None, &choices, true), Some(1));
        assert_eq!(review_source(None, &choices, false), None);
        assert_eq!(review_source(Some(&choices[1]), &choices, false), None);
    }
}
