use super::*;

const OWN_CAMERA: &str = "local-camera";

impl Telinha {
    pub(super) fn sync_camera_focus(&self) {
        *self.backend.media.focused_camera.lock() = if self.gallery {
            None
        } else {
            self.camera_focus.track().map(str::to_owned)
        };
    }

    fn own_camera_stream(&self) -> Option<RemoteStream> {
        let (id, _) = self.camera_publishing.as_ref()?;
        Some(RemoteStream {
            id: id.clone(),
            title: tr!(common.you).into(),
            participant: OWN_CAMERA.into(),
            avatar_url: self.account.as_ref().map(|a| a.avatar_url.clone()),
            kind: VideoKind::Camera,
        })
    }

    pub(super) fn refresh_own_camera_focus(&mut self) {
        if self.camera_focus.participant() == Some(OWN_CAMERA)
            && let Some(stream) = self.own_camera_stream()
        {
            self.camera_focus.choose(Some(&stream));
            self.sync_camera_focus();
        }
    }

    fn focus_camera(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let stream = self
            .cameras
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .or_else(|| self.own_camera_stream().filter(|s| s.id == id));
        let Some(stream) = stream else {
            return false;
        };
        self.set_gallery(false, cx);
        self.set_local_preview(false, cx);
        self.camera_focus.choose(Some(&stream));
        self.camera_focus_title = stream.title.clone();
        self.sync_camera_focus();
        self.controls_visible = true;
        self.ghost_visible = true;
        self.mouse_at = Instant::now();
        cx.notify();
        true
    }

    fn fullscreen_camera(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_camera(id, cx) {
            if !self.fullscreen {
                window.toggle_fullscreen();
            }
            self.fullscreen = true;
            cx.notify();
        }
    }

    pub(super) fn clear_camera_focus(&mut self) {
        self.camera_focus.clear_focus();
        self.camera_focus_title.clear();
        self.sync_camera_focus();
    }

    pub(super) fn exit_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fullscreen {
            window.toggle_fullscreen();
        }
        self.fullscreen = false;
        self.controls_visible = true;
        self.ghost_visible = true;
        cx.notify();
    }

    pub(super) fn choose_camera(&mut self, cx: &mut Context<Self>) {
        self.close_source_picker(cx);
        self.camera_request += 1;
        self.camera_picker = true;
        self.camera_loading = true;
        self.camera_devices.clear();
        self.camera_selected = None;
        self.camera_error = None;
        let _ = self.backend.commands.send(Command::Cameras {
            generation: self.generation,
            request: self.camera_request,
        });
        cx.notify();
    }

    fn start_camera(&mut self, cx: &mut Context<Self>) {
        if self.camera_starting || self.camera_loading {
            return;
        }
        if let Some(device) = self
            .camera_selected
            .and_then(|index| self.camera_devices.get(index))
            .cloned()
        {
            self.camera_request += 1;
            self.camera_starting = true;
            self.camera_error = None;
            let _ = self.backend.commands.send(Command::StartCamera {
                request: self.camera_request,
                device,
            });
            cx.notify();
        }
    }

    pub(super) fn stop_camera(&mut self, cx: &mut Context<Self>) {
        self.camera_request += 1;
        self.camera_starting = false;
        self.camera_picker = false;
        self.camera_loading = false;
        self.clear_own_camera(cx);
        let _ = self.backend.commands.send(Command::StopCamera {
            request: self.camera_request,
        });
        cx.notify();
    }

    pub(super) fn drop_camera_image(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.camera_focus.removed(id) {
            self.camera_focus.recover(&self.cameras, id);
            self.sync_camera_focus();
        }
        self.clear_camera_image(id, cx);
    }

    pub(super) fn clear_camera_image(&mut self, id: &str, cx: &mut Context<Self>) {
        self.backend.media.cameras.lock().remove(id);
        if let Some(image) = self.camera_images.remove(id) {
            cx.drop_image(image, None);
        }
    }

    pub(super) fn clear_own_camera(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _)) = self.camera_publishing.take() {
            self.drop_camera_image(&id, cx);
        }
    }

    pub(super) fn reset_cameras(&mut self, cx: &mut Context<Self>) {
        self.camera_request += 1;
        self.camera_picker = false;
        self.camera_starting = false;
        self.camera_loading = false;
        self.camera_error = None;
        self.camera_publishing = None;
        self.camera_focus.choose(None);
        self.camera_focus_title.clear();
        self.sync_camera_focus();
        self.cameras.clear();
        self.backend.media.cameras.lock().clear();
        for (_, image) in self.camera_images.drain() {
            cx.drop_image(image, None);
        }
    }

    pub(super) fn camera_count(&self) -> usize {
        self.cameras.len() + usize::from(self.camera_publishing.is_some())
    }

    pub(super) fn camera_tile(
        &self,
        id: &str,
        name: &str,
        avatar: Option<&str>,
        own: bool,
        height: impl Into<Length>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = id.to_owned();
        let fullscreen_id = id.to_owned();
        let watching = !own && self.backend.media.watching.borrow().contains(id);
        div()
            .id(SharedString::from(format!("camera-{id}")))
            .map(keyboard_control)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.focus_camera(&selected, cx);
            }))
            .relative()
            .w_full()
            .min_w_0()
            .h(height.into())
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(rgb(SUNK))
            .border_1()
            .border_color(rgb(if self.camera_focus.track() == Some(id) {
                FG
            } else {
                CONTROL_LINE
            }))
            .flex()
            .items_center()
            .justify_center()
            .map(|tile| {
                if let Some(image) = self.camera_images.get(id) {
                    tile.child(
                        img(image.clone())
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    )
                } else {
                    tile.child(self.avatar(avatar, name, 48.))
                }
            })
            .when(watching, |tile| {
                tile.child(
                    div()
                        .absolute()
                        .top_2()
                        .right_2()
                        .child(self.stop_watching_button(id, cx)),
                )
            })
            .child(
                div()
                    .absolute()
                    .left_2()
                    .right_2()
                    .bottom_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .min_w_0()
                            .rounded(px(5.))
                            .bg(gpui::rgba(0x17181ACC))
                            .child(icon("icons/camera.svg", 12., if own { LIVE } else { FG }))
                            .child(div().min_w_0().truncate().text_xs().child(if own {
                                tr!(common.you).to_owned()
                            } else {
                                name.to_owned()
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        button_with_icon(
                            SharedString::from(format!("camera-fullscreen-{id}")),
                            "",
                            "icons/fullscreen.svg",
                            false,
                        )
                        .size(px(34.))
                        .px_0()
                        .bg(gpui::rgba(0x17181ACC))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.fullscreen_camera(&fullscreen_id, window, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn camera_tiles(&self, height: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut tiles: Vec<_> = self
            .cameras
            .iter()
            .map(|camera| {
                self.camera_tile(
                    &camera.id,
                    &camera.title,
                    camera.avatar_url.as_deref(),
                    false,
                    px(height),
                    cx,
                )
            })
            .collect();
        if let Some((id, _)) = &self.camera_publishing {
            tiles.push(self.camera_tile(
                id,
                tr!(common.you),
                self.account.as_ref().map(|a| a.avatar_url.as_str()),
                true,
                px(height),
                cx,
            ));
        }
        tiles
    }

    pub(super) fn camera_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let can_start =
            !self.camera_loading && !self.camera_starting && self.camera_selected.is_some();
        let mut list = div()
            .id("camera-devices")
            .track_scroll(&self.device_list.scroll)
            .px_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        if self.camera_loading {
            list = list.child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(rgb(SUNK))
                    .text_color(rgb(MUTED))
                    .whitespace_normal()
                    .child(tr!(cameras.loading)),
            );
        } else if let Some(message) = &self.camera_error {
            list = list.child(
                div()
                    .p_4()
                    .rounded(px(10.))
                    .bg(rgb(SUNK))
                    .text_color(rgb(WARN))
                    .whitespace_normal()
                    .child(message.clone()),
            );
        } else if self.camera_devices.is_empty() {
            list = list.child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(rgb(SUNK))
                    .text_color(rgb(MUTED))
                    .whitespace_normal()
                    .child(tr!(cameras.empty)),
            );
        }
        for (index, device) in self.camera_devices.iter().enumerate() {
            let selected = self.camera_selected == Some(index);
            let has_message = self.camera_loading || self.camera_error.is_some();
            list = list.child(
                self.device_list
                    .row(index + usize::from(has_message), cx)
                    .child(
                        div()
                            .id(("camera-device", index))
                            .when(!self.camera_starting, keyboard_control)
                            .w_full()
                            .min_w_0()
                            .p_4()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(if selected { FG } else { CONTROL_LINE }))
                            .bg(rgb(if selected { PANEL } else { SUNK }))
                            .flex()
                            .items_center()
                            .gap_3()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(PANEL)))
                            .when(self.camera_starting, |card| {
                                card.opacity(0.5).cursor_default()
                            })
                            .child(icon("icons/camera.svg", 24., FG))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .child(device.name.clone()),
                            )
                            .when(selected, |card| {
                                card.child(icon("icons/check.svg", 18., FG))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.camera_starting {
                                    this.camera_selected = Some(index);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        div()
            .track_focus(&self.picker_focus)
            .flex_1()
            .min_h_0()
            .px_6()
            .pb_5()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(640.))
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(24.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(tr!(cameras.title)),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(MUTED))
                                            .whitespace_normal()
                                            .child(tr!(cameras.description)),
                                    ),
                            )
                            .child(
                                button_with_icon(
                                    "refresh-cameras",
                                    tr!(common.refresh),
                                    "icons/refresh.svg",
                                    false,
                                )
                                .when(self.camera_loading || self.camera_starting, disabled_button)
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if !this.camera_loading && !this.camera_starting {
                                            this.choose_camera(cx);
                                        }
                                    },
                                )),
                            ),
                    )
                    .child(list)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .whitespace_normal()
                                    .text_color(rgb(MUTED))
                                    .child(tr!(cameras.visibility)),
                            )
                            .child(quiet_button("cancel-camera", tr!(common.cancel)).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.stop_camera(cx);
                                }),
                            ))
                            .child(
                                button_with_icon(
                                    "start-camera",
                                    if self.camera_starting {
                                        tr!(cameras.starting)
                                    } else {
                                        tr!(cameras.start)
                                    },
                                    "icons/camera.svg",
                                    true,
                                )
                                .when(!can_start, disabled_button)
                                .on_click(cx.listener(|this, _, _, cx| this.start_camera(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}
