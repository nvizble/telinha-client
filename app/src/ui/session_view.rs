use super::*;

fn quality_labels(
    quality: Quality,
    status: Option<&crate::adaptive::Status>,
    captured_fps: u64,
    compact: bool,
) -> (String, String) {
    // A lower measured rate during adaptation doesn't change the selected cap.
    let label = tr!(stage.quality, quality = quality.label());
    let Some(status) = status.filter(|s| s.width > 0) else {
        return (label, tr!(stage.quality_waiting).to_owned());
    };
    let fps = status
        .sent_fps
        .map(|fps| tr!(stage.measured_fps, fps = fps))
        .unwrap_or_else(|| tr!(stage.captured_fps, fps = captured_fps));
    let detail = if !compact && let Some(bitrate) = status.bitrate {
        tr!(
            stage.bitrate,
            width = status.width,
            height = status.height,
            fps = fps,
            mbps = bitrate as f64 / 1_000_000.
        )
    } else {
        tr!(
            stage.quality_stats,
            width = status.width,
            height = status.height,
            fps = fps
        )
    };
    (label, detail)
}

impl Telinha {
    pub(super) fn top(&self, cx: &mut Context<Self>) -> AnyElement {
        // In a new room these same actions are already in the center of the stage.
        let show_invite = self.picker
            || self.camera_picker
            || self.publishing.is_some()
            || self.auto_join.active.is_some()
            || self.participants.len() > 1
            || self.has_playback();
        let context = if let Some(call) = &self.auto_join.active {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(format!("# {}", call.channel_name)),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(MUTED))
                        .truncate()
                        .child(call.guild_name.clone()),
                )
        } else if show_invite && let Some(room) = &self.room {
            div().flex().child(
                div()
                    .id("header-copy-code")
                    .map(keyboard_control)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(44.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(PANEL)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .font_family(mono())
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(room.grouped()),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(MUTED))
                                    .child(tr!(stage.copy_code)),
                            ),
                    )
                    .child(icon("icons/copy.svg", 16., MUTED))
                    .on_click(cx.listener(|this, _, _, cx| this.copy(false, cx))),
            )
        } else {
            div()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(tr!(stage.link_session))
        };
        div()
            .h(px(68.))
            .flex_shrink_0()
            .px_6()
            .flex()
            .items_center()
            .gap_4()
            .child(crate::home_logo::wordmark(76., self.holiday))
            .child(div().w(px(1.)).h(px(26.)).bg(rgb(LINE)))
            .child(div().flex_1().min_w_0().child(context))
            .child(self.people_menu(cx))
            .when(show_invite, |header| {
                header.child(
                    button_with_icon("invite", tr!(stage.copy_link), "icons/link.svg", false)
                        .on_click(cx.listener(|this, _, _, cx| this.copy(true, cx))),
                )
            })
            .child(self.account_bar(cx))
            .into_any_element()
    }

    pub(super) fn stage(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let label_bottom = if self.fullscreen && self.controls_visible {
            self.overlay_bottom(window)
        } else {
            24.
        };
        let camera_count = self.camera_count();
        let camera_focused = self.camera_focus.participant().is_some();
        let camera_gallery = self.cameras_only();
        let mut well = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .bg(rgb(STAGE))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .when(!self.fullscreen, |well| well.rounded(px(10.)));
        if self.gallery || camera_gallery {
            well = well.child(self.gallery_view(window, cx));
        } else if camera_focused {
            if let Some(image) = self
                .camera_focus
                .track()
                .and_then(|id| self.camera_images.get(id))
            {
                well = well.bg(rgb(0)).child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                );
            } else {
                well = well.child(empty_state(
                    "icons/camera.svg",
                    if self.camera_focus.track().is_some() {
                        tr!(stage.receiving_camera)
                    } else {
                        tr!(stage.camera_interrupted)
                    },
                    tr!(stage.choose_other),
                ));
            }
            if !self.fullscreen || self.ghost_visible {
                let opacity = if self.fullscreen {
                    0.22 * (1.0
                        - ((self.mouse_at.elapsed().as_secs_f32() - 5.0) / 0.35).clamp(0.0, 1.0))
                } else {
                    1.0
                };
                well = well.child(
                    div()
                        .absolute()
                        .left(px(24.))
                        .bottom(px(label_bottom))
                        .flex()
                        .items_center()
                        .gap_3()
                        .opacity(opacity)
                        .when(!self.fullscreen, |label| {
                            label
                                .px_3()
                                .py_2()
                                .rounded(px(8.))
                                .bg(gpui::rgba(0x17181AD9))
                        })
                        .child(
                            svg()
                                .path("logo.svg")
                                .w(px(53.))
                                .h(px(17.))
                                .text_color(rgb(FG)),
                        )
                        .child(div().w(px(1.)).h(px(13.)).bg(rgb(FG)).opacity(0.7))
                        .child(
                            div()
                                .max_w(px(220.))
                                .text_size(px(12.))
                                .truncate()
                                .child(self.camera_focus_title.clone()),
                        ),
                );
            }
        } else if let Some(image) = if self.local_preview {
            &self.local_preview_image
        } else {
            &self.image
        } {
            well = well.bg(rgb(0)).child(
                img(image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
            if self.local_preview {
                if !self.fullscreen {
                    well = well.child(
                        div()
                            .absolute()
                            .bottom_4()
                            .left_4()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(gpui::rgba(0x17181AD9))
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .child(icon("icons/mute.svg", 15., MUTED))
                            .child(tr!(stage.silent_preview)),
                    );
                } else if self.ghost_visible {
                    let opacity = 0.22
                        * (1.0
                            - ((self.mouse_at.elapsed().as_secs_f32() - 5.0) / 0.35)
                                .clamp(0.0, 1.0));
                    let name = self
                        .account
                        .as_ref()
                        .map(|a| a.display_name.clone())
                        .or_else(|| self.guest_name.clone())
                        .unwrap_or_else(|| tr!(common.you).into());
                    well = well.child(
                        div()
                            .absolute()
                            .left(px(24.))
                            .bottom(px(label_bottom))
                            .flex()
                            .items_center()
                            .gap_3()
                            .opacity(opacity)
                            .child(
                                svg()
                                    .path("logo.svg")
                                    .w(px(53.))
                                    .h(px(17.))
                                    .text_color(rgb(FG)),
                            )
                            .child(div().w(px(1.)).h(px(13.)).bg(rgb(FG)).opacity(0.7))
                            .child(
                                div()
                                    .max_w(px(220.))
                                    .text_size(px(12.))
                                    .truncate()
                                    .child(name),
                            ),
                    );
                }
            } else if let Some(stream) = self
                .streams
                .iter()
                .find(|s| self.backend.media.selected_track.lock().as_ref() == Some(&s.id))
            {
                if self.fullscreen && self.ghost_visible {
                    let person_id = telinha_shared::discord_user_id(&stream.participant)
                        .map(|id| format!("discord:{id}"))
                        .unwrap_or_else(|| stream.participant.clone());
                    let name = self
                        .participants
                        .iter()
                        .find(|p| p.id == person_id)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| {
                            stream
                                .title
                                .split(" · ")
                                .next()
                                .unwrap_or(&stream.title)
                                .to_owned()
                        });
                    let opacity = 0.22
                        * (1.0
                            - ((self.mouse_at.elapsed().as_secs_f32() - 5.0) / 0.35)
                                .clamp(0.0, 1.0));
                    well = well.child(
                        div()
                            .absolute()
                            .left(px(24.))
                            .bottom(px(label_bottom))
                            .flex()
                            .items_center()
                            .gap_3()
                            .opacity(opacity)
                            .child(
                                svg()
                                    .path("logo.svg")
                                    .w(px(53.))
                                    .h(px(17.))
                                    .text_color(rgb(FG)),
                            )
                            .child(div().w(px(1.)).h(px(13.)).bg(rgb(FG)).opacity(0.7))
                            .child(
                                div()
                                    .max_w(px(220.))
                                    .text_size(px(12.))
                                    .truncate()
                                    .child(name),
                            ),
                    );
                } else if !self.fullscreen {
                    well = well.child(
                        div()
                            .absolute()
                            .bottom_4()
                            .left_4()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(gpui::rgba(0x17181AD9))
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .child(self.avatar(stream.avatar_url.as_deref(), &stream.title, 24.))
                            .child(div().max_w(px(260.)).truncate().child(stream.title.clone()))
                            .child(div().ml_1().size(px(6.)).rounded_full().bg(rgb(LIVE))),
                    );
                }
            }
        } else if self.local_preview {
            well = well.child(empty_state(
                "icons/eye.svg",
                tr!(stage.preparing_preview),
                tr!(stage.local_only),
            ));
        } else if self.stream_selection.stopped() && !self.streams.is_empty() {
            well = well.child(empty_state(
                "icons/monitor.svg",
                tr!(stage.choose_stream),
                tr!(stage.resume_hint),
            ));
        } else if !self.streams.is_empty() {
            let waiting = self.stream_selection.track().is_none() && !self.reconnecting;
            well = well.child(empty_state(
                "icons/monitor.svg",
                if waiting {
                    tr!(stage.stream_interrupted)
                } else {
                    tr!(stage.receiving_stream)
                },
                if waiting && self.fullscreen {
                    tr!(stage.escape_hint)
                } else if waiting {
                    tr!(stage.interrupted_hint)
                } else {
                    tr!(stage.receiving_hint)
                },
            ));
        } else if let Some(name) = &self.publishing {
            well = well.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_5()
                    .p_8()
                    .max_w(px(600.))
                    .child(
                        div()
                            .size(px(64.))
                            .rounded(px(16.))
                            .bg(gpui::rgba(0xF0443A14))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icons/share.svg", 30., LIVE)),
                    )
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr!(stage.live)),
                    )
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .text_center()
                            .max_w(px(480.))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .text_center()
                            .child(tr!(stage.watch_friends)),
                    ),
            );
        } else if self.auto_join.active.is_some() || self.participants.len() > 1 {
            well = well.child(empty_state(
                "icons/monitor.svg",
                tr!(gallery.empty),
                tr!(stage.share_prompt),
            ));
        } else {
            let mut empty = div()
                .flex()
                .flex_col()
                .items_center()
                .gap_5()
                .p_8()
                .max_w(px(620.))
                .child(
                    div()
                        .size(px(56.))
                        .rounded(px(14.))
                        .bg(rgb(BG))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("icons/link.svg", 26., MUTED)),
                )
                .child(
                    div()
                        .text_size(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!(stage.ready)),
                )
                .child(div().text_color(rgb(MUTED)).child(tr!(stage.share_link)));
            if let Some(room) = &self.room {
                empty = empty
                    .child(
                        div()
                            .mt_1()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .px_4()
                                    .h(px(44.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(rgb(BG))
                                    .font_family(mono())
                                    .text_sm()
                                    .child(format!("telinha.tech/j/{}", room.as_str())),
                            )
                            .child(
                                button_with_icon(
                                    "copy-link",
                                    tr!(stage.copy_link),
                                    "icons/copy.svg",
                                    true,
                                )
                                .h(px(44.))
                                .on_click(cx.listener(|this, _, _, cx| this.copy(true, cx))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(MUTED))
                                    .child(tr!(stage.use_code)),
                            )
                            .child(div().font_family(mono()).text_sm().child(room.grouped()))
                            .child(
                                button_with_icon(
                                    "copy-code",
                                    tr!(stage.copy_code),
                                    "icons/copy.svg",
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.copy(false, cx))),
                            ),
                    );
            }
            well = well.child(empty);
        }
        if !self.gallery
            && !camera_gallery
            && !self.local_preview
            && (!self.fullscreen || self.controls_visible)
        {
            let remote = if camera_focused {
                self.camera_focus
                    .track()
                    .filter(|id| self.cameras.iter().any(|c| &c.id == id))
            } else {
                self.stream_selection.track()
            };
            if let Some(id) = remote {
                well = well.child(
                    div()
                        .absolute()
                        .top_3()
                        .right_3()
                        .child(self.stop_watching_button(id, cx)),
                );
            }
        }
        let mut stage = div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .gap_3()
            .when(!self.fullscreen, |stage| stage.mx_4())
            .child(well);
        if !self.gallery
            && !self.fullscreen
            && ((!self.streams.is_empty()
                && (camera_focused
                    || self.stream_selection.track().is_none()
                    || self.local_preview)
                || self.streams.len() > 1)
                || (camera_count > 0 && !camera_gallery))
        {
            let mut list = div()
                .id("stream-list")
                .p_1()
                .track_scroll(&self.stream_list.scroll)
                .w(px(if camera_count > 0 { 220. } else { 184. }))
                .flex_shrink_0()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .when(!self.streams.is_empty(), |list| {
                    list.child(
                        div()
                            .px_2()
                            .py_2()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(tr!(stage.streams, count = self.streams.len())),
                    )
                });
            for (index, stream) in self.streams.iter().enumerate() {
                let id = stream.id.clone();
                let active = !camera_focused
                    && !self.local_preview
                    && self.stream_selection.track() == Some(id.as_str());
                list = list.child(
                    self.stream_list.row(index + 1, cx).child(
                        div()
                            .id(SharedString::from(id.clone()))
                            .map(keyboard_control)
                            .flex_shrink_0()
                            .min_h(px(96.))
                            .p_3()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(if active { FG } else { CONTROL_LINE }))
                            .bg(rgb(if active { PANEL } else { BG }))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(PANEL)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(self.avatar(
                                        stream.avatar_url.as_deref(),
                                        &stream.title,
                                        28.,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_sm()
                                            .truncate()
                                            .child(stream.title.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .mt_3()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(div().size(px(5.)).rounded_full().bg(rgb(LIVE)))
                                    .child(if active {
                                        tr!(stage.watching)
                                    } else {
                                        tr!(stage.watch)
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.select_stream(Some(id.clone()), cx)
                            })),
                    ),
                );
            }
            if camera_count > 0 {
                list = list.child(
                    div()
                        .px_2()
                        .py_2()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(tr!(stage.cameras, camera_count = camera_count)),
                );
                let first = self.streams.len() + usize::from(!self.streams.is_empty()) + 1;
                for (index, tile) in self.camera_tiles(150., cx).into_iter().enumerate() {
                    list = list.child(self.stream_list.row(first + index, cx).child(tile));
                }
            }
            stage = stage.child(list);
        }
        if self.fullscreen && self.controls_visible {
            stage = stage.child(
                div()
                    .absolute()
                    .bottom_4()
                    .left_4()
                    .right_4()
                    .child(self.controls(window, cx)),
            );
        }
        stage.into_any_element()
    }

    fn volume_slider(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let bounds = self.volume_bounds.clone();
        let width = if compact { 72. } else { 96. };
        let fill = width * f32::from(self.volume) / 100.;
        div()
            .id("volume-slider")
            .map(keyboard_control)
            .relative()
            .w(px(width))
            .h(px(32.))
            .rounded(px(6.))
            .mx_2()
            .flex_shrink_0()
            .cursor_pointer()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if let Some(value) = volume_key(this.volume, &event.keystroke.key) {
                    this.set_volume(value, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(
                canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(14.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(CONTROL_LINE)),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(14.))
                    .w(px(fill))
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(FG)),
            )
            .child(
                div()
                    .absolute()
                    .left(px((fill - 5.).clamp(-5., width - 5.)))
                    .top(px(10.))
                    .size(px(12.))
                    .rounded_full()
                    .bg(rgb(FG)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.dragging_volume = true;
                    this.volume_at(event.position.x, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging_volume = false),
            )
            .into_any_element()
    }

    fn live_quality(&self, compact: bool, align_right: bool, cx: &mut Context<Self>) -> AnyElement {
        let changing = self.quality_menu == QualityMenu::Changing;
        let open = self.quality_menu == QualityMenu::Open;
        let (label, detail) = quality_labels(
            self.quality,
            self.quality_status.as_ref(),
            self.fps,
            compact,
        );
        let trigger = button_base("live-quality", false)
            .px_2()
            .h(px(44.))
            .when(open, |button| button.border_color(rgb(FG)).bg(rgb(PANEL)))
            .when(changing || self.reconnecting, disabled_button)
            .hover(|style| style.bg(rgb(PANEL)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .child(if changing {
                                tr!(stage.changing_quality).to_owned()
                            } else {
                                label
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(15.))
                            .text_color(rgb(MUTED))
                            .child(detail),
                    ),
            )
            .child(icon("icons/chevron.svg", 13., MUTED))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                if this.reconnecting
                    || this.quality_menu == QualityMenu::Changing
                    || this.publishing.is_none()
                {
                    return;
                }
                this.account_menu_open = false;
                this.participants_open = false;
                this.quality_menu = if this.quality_menu == QualityMenu::Open {
                    QualityMenu::Closed
                } else {
                    this.focus_popover(window, cx);
                    QualityMenu::Open
                };
                cx.notify();
            }));
        let mut anchor = div().relative().flex_shrink_0().child(trigger);
        if open {
            let menu = div()
                .id("live-quality-menu")
                .track_focus(&self.popover_focus)
                .absolute()
                .bottom(px(52.))
                .when(align_right, |menu| menu.right_0())
                .when(!align_right, |menu| menu.left_0())
                .w(px(252.))
                .p_3()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(SUNK))
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(self.quality_choices(false, cx));
            anchor = anchor.child(deferred(menu).with_priority(3));
        }
        anchor.into_any_element()
    }

    fn playback_controls(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .child(
                button_with_icon(
                    "view-layout",
                    if self.gallery {
                        tr!(stage.spotlight)
                    } else {
                        tr!(stage.gallery)
                    },
                    if self.gallery {
                        "icons/monitor.svg"
                    } else {
                        "icons/gallery.svg"
                    },
                    false,
                )
                .px_3()
                .when(self.gallery, |button| {
                    button.border_color(rgb(FG)).bg(rgb(PANEL))
                })
                .on_click(cx.listener(|this, _, _, cx| this.set_gallery(!this.gallery, cx))),
            )
            .child(
                button_with_icon(
                    "fullscreen",
                    if self.fullscreen {
                        tr!(stage.reduce)
                    } else {
                        tr!(stage.fullscreen)
                    },
                    if self.fullscreen {
                        "icons/restore.svg"
                    } else {
                        "icons/fullscreen.svg"
                    },
                    false,
                )
                .px_3()
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.fullscreen {
                        this.exit_fullscreen(window, cx);
                    } else {
                        window.toggle_fullscreen();
                        this.fullscreen = true;
                    }
                    this.controls_visible = true;
                    this.ghost_visible = true;
                    this.mouse_at = Instant::now();
                    cx.notify();
                })),
            )
            .child(
                button_with_icon(
                    "mute",
                    if self.volume == 0 {
                        tr!(stage.unmute)
                    } else {
                        tr!(stage.mute)
                    },
                    if self.volume == 0 {
                        "icons/mute.svg"
                    } else {
                        "icons/volume.svg"
                    },
                    false,
                )
                .px_2()
                .border_color(rgba(0))
                .bg(rgba(0))
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = if this.volume == 0 {
                        this.previous_volume.max(1)
                    } else {
                        0
                    };
                    this.set_volume(next, cx);
                })),
            )
            .child(self.volume_slider(compact, cx))
            .child(
                div()
                    .w(px(40.))
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child(format!("{}%", self.volume)),
            )
    }

    fn broadcast_controls(&self, cx: &mut Context<Self>) -> Div {
        let camera_on = self.camera_publishing.is_some() || self.camera_starting;
        let mut group = div().flex_shrink_0().flex().items_center().gap_2();
        if self.publishing.is_some() {
            group = group.child(
                button_with_icon(
                    "local-preview",
                    if self.local_preview {
                        tr!(stage.hide_preview)
                    } else {
                        tr!(stage.show_preview)
                    },
                    "icons/eye.svg",
                    false,
                )
                .px_3()
                .when(self.local_preview, |button| {
                    button.border_color(rgb(FG)).bg(rgb(PANEL))
                })
                .on_click(
                    cx.listener(|this, _, _, cx| this.set_local_preview(!this.local_preview, cx)),
                ),
            );
        }
        group = group.child(
            button_with_colored_icon(
                "webcam",
                if self.camera_starting {
                    tr!(stage.cancel_camera)
                } else if camera_on {
                    tr!(stage.stop_camera)
                } else {
                    tr!(cameras.start)
                },
                if camera_on {
                    "icons/camera-off.svg"
                } else {
                    "icons/camera.svg"
                },
                false,
                if camera_on { LIVE_TEXT } else { FG },
            )
            .px_3()
            .on_click(cx.listener(|this, _, _, cx| {
                if this.camera_publishing.is_some() || this.camera_starting {
                    this.stop_camera(cx);
                } else {
                    this.choose_camera(cx);
                }
            })),
        );
        if self.publishing.is_some() {
            group = group
                .child(
                    button_with_icon(
                        "switch-screen",
                        tr!(picker.switch),
                        "icons/refresh.svg",
                        false,
                    )
                    .px_3()
                    .when(self.quality_menu == QualityMenu::Changing, disabled_button)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_source(cx))),
                )
                .child(
                    button_with_colored_icon(
                        "stop",
                        tr!(stage.stop),
                        "icons/stop.svg",
                        false,
                        LIVE_TEXT,
                    )
                    .px_3()
                    .border_color(rgb(LIVE_TEXT))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.backend.commands.send(Command::StopSharing);
                        cx.notify();
                    })),
                );
        } else {
            group = group.child(
                button_with_icon("share", tr!(stage.share), "icons/share.svg", true)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_source(cx))),
            );
        }
        group
            .child(div().mx_1().w(px(1.)).h(px(26.)).bg(rgb(LINE)))
            .child(
                quiet_button("leave", tr!(stage.leave))
                    .px_2()
                    .child(icon("icons/exit.svg", 16., MUTED))
                    .on_click(cx.listener(|this, _, window, cx| this.leave(window, cx))),
            )
    }

    pub(super) fn overlay_bottom(&self, window: &Window) -> f32 {
        if self.connection == Connection::Home {
            return 176.;
        }
        let width =
            f32::from(window.viewport_size().width) - if self.fullscreen { 32. } else { 0. };
        let bottom = if stack_controls(width, self.has_playback(), self.publishing.is_some()) {
            140.
        } else {
            88.
        };
        bottom + if self.fullscreen { 16. } else { 0. }
    }

    pub(super) fn controls(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let playback = self.has_playback();
        let sharing = self.publishing.is_some();
        let width = window.viewport_size().width - px(if self.fullscreen { 32. } else { 0. });
        let compact = width < px(1100.);
        // Keep the labels when space gets tight. Playback and publication have
        // different effects, so they wrap as groups instead of individual icons.
        let stacked = stack_controls(f32::from(width), playback, sharing);
        let mut status = div().flex_1().min_w_0().flex().items_center().gap_2();
        if playback {
            status = status.child(self.playback_controls(compact, cx));
        }
        if sharing {
            status = status
                .when(playback, |bar| bar.child(div().flex_1()))
                .child(live_badge())
                .child(self.live_quality(compact, stacked && playback, cx));
        } else if !playback {
            status = status.child(
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child(tr!(stage.ready_to_share)),
            );
        }
        let actions = self.broadcast_controls(cx);
        let mut bar = div()
            .flex_shrink_0()
            .px_4()
            .flex()
            .gap_3()
            .items_center()
            .when(self.fullscreen, |row| {
                row.bg(rgba(0x2A2C30F5)).rounded(px(12.))
            });
        if stacked {
            bar = bar
                .flex_col()
                .py_3()
                .child(status.flex_none().w_full().justify_center())
                .child(actions);
        } else {
            bar = bar.h(px(72.)).child(status).child(actions);
        }
        bar.into_any_element()
    }

    fn has_playback(&self) -> bool {
        !self.streams.is_empty()
            || self.local_preview
            || self.gallery
            || self.camera_count() > 0
            || self.camera_focus.participant().is_some()
            || self.fullscreen
    }
}

fn volume_key(value: u8, key: &str) -> Option<u8> {
    match key {
        "left" | "down" => Some(value.saturating_sub(5)),
        "right" | "up" => Some((value + 5).min(100)),
        "home" => Some(0),
        "end" => Some(100),
        _ => None,
    }
}

fn stack_controls(width: f32, playback: bool, sharing: bool) -> bool {
    match (playback, sharing) {
        (true, true) => width < 1730.,
        (true, false) => width < 1060.,
        (false, true) => width < 1160.,
        (false, false) => false,
    }
}

pub(super) fn empty_state(
    path: &'static str,
    title: &'static str,
    description: &'static str,
) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_4()
        .p_8()
        .child(
            div()
                .size(px(64.))
                .rounded(px(16.))
                .bg(rgb(BG))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(path, 30., MUTED)),
        )
        .child(
            div()
                .mt_2()
                .text_size(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .text_color(rgb(MUTED))
                .text_center()
                .child(description),
        )
}

#[cfg(test)]
mod tests {
    use super::{quality_labels, stack_controls, volume_key};
    use crate::adaptive::Status;
    use telinha_shared::Quality;

    #[test]
    fn playback_keys_cover_the_full_volume_range() {
        for key in ["left", "down"] {
            assert_eq!(volume_key(50, key), Some(45));
            assert_eq!(volume_key(2, key), Some(0));
        }
        for key in ["up", "right"] {
            assert_eq!(volume_key(50, key), Some(55));
            assert_eq!(volume_key(99, key), Some(100));
        }
        assert_eq!(volume_key(70, "home"), Some(0));
        assert_eq!(volume_key(30, "end"), Some(100));
        assert_eq!(volume_key(30, "tab"), None);
    }

    #[test]
    fn controls_keep_action_labels_at_the_minimum_and_default_sizes() {
        assert!(!stack_controls(900., false, false));
        assert!(stack_controls(900., false, true));
        assert!(stack_controls(900., true, false));
        assert!(stack_controls(900., true, true));
        assert!(!stack_controls(1120., true, false));
        assert!(stack_controls(1120., true, true));
        assert!(!stack_controls(1920., true, true));
    }

    #[test]
    fn live_control_distinguishes_the_selected_limit_from_measured_quality() {
        let status = Status {
            width: 1280,
            height: 720,
            sent_fps: Some(28.8),
            bitrate: Some(2_200_000),
        };
        let (label, detail) = quality_labels(Quality::FullHd60, Some(&status), 30, false);
        assert!(label.contains(Quality::FullHd60.label()));
        assert_eq!(detail, "1280×720 · 29 fps · 2.2 Mb/s");
        let (compact, detail) = quality_labels(Quality::FullHd60, Some(&status), 30, true);
        assert_eq!(compact, label);
        assert_eq!(detail, "1280×720 · 29 fps");
        let (upgraded, waiting) = quality_labels(Quality::QuadHd30, None, 30, true);
        assert!(upgraded.contains(Quality::QuadHd30.label()));
        assert_eq!(waiting, tr!(stage.quality_waiting));
    }
}
