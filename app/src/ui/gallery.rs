use super::*;
use crate::stream_selection::{GALLERY_PAGE_SIZE, WatchPlan, page_range};

enum Tile<'a> {
    Screen(&'a RemoteStream),
    OwnScreen,
    Camera(&'a RemoteStream),
    OwnCamera(&'a str),
}

impl Telinha {
    fn tile_count(&self) -> usize {
        self.streams.len() + self.camera_count() + usize::from(self.publishing.is_some())
    }

    fn visible_tiles(&self) -> impl Iterator<Item = Tile<'_>> {
        let range = page_range(self.gallery_page, self.tile_count());
        self.streams
            .iter()
            .map(Tile::Screen)
            .chain(self.publishing.as_ref().map(|_| Tile::OwnScreen))
            .chain(self.cameras.iter().map(Tile::Camera))
            .chain(
                self.camera_publishing
                    .as_ref()
                    .map(|(id, _)| Tile::OwnCamera(id)),
            )
            .skip(range.start)
            .take(range.len())
    }

    pub(super) fn cameras_only(&self) -> bool {
        self.camera_count() > 0
            && self.streams.is_empty()
            && self.publishing.is_none()
            && self.camera_focus.participant().is_none()
    }

    pub(super) fn own_screen_visible(&self) -> bool {
        self.publishing.is_some()
            && page_range(self.gallery_page, self.tile_count()).contains(&self.streams.len())
    }

    // Only sample the stage. Capturing a camera, a screen preview or an
    // off-page tile in the background is not evidence of video playback.
    #[cfg(target_os = "windows")]
    pub(super) fn visible_video_frames(&self) -> [Option<usize>; GALLERY_PAGE_SIZE] {
        let mut frames = [None; GALLERY_PAGE_SIZE];
        if self.gallery || self.cameras_only() {
            for (slot, tile) in frames.iter_mut().zip(self.visible_tiles()) {
                let image = match tile {
                    Tile::Screen(s) => self.screen_images.get(&s.id),
                    Tile::OwnScreen => self.local_preview_image.as_ref(),
                    Tile::Camera(c) => self.camera_images.get(&c.id),
                    Tile::OwnCamera(id) => self.camera_images.get(id),
                };
                *slot = image.map(|image| image.id.0);
            }
        } else {
            let image = if self.camera_focus.participant().is_some() {
                self.camera_focus
                    .track()
                    .and_then(|id| self.camera_images.get(id))
            } else if self.local_preview {
                self.local_preview_image.as_ref()
            } else {
                self.image.as_ref()
            };
            frames[0] = image.map(|image| image.id.0);
        }
        frames
    }

    pub(super) fn refresh_watch_plan(&mut self, cx: &mut Context<Self>) {
        self.gallery_page =
            page_range(self.gallery_page, self.tile_count()).start / GALLERY_PAGE_SIZE;
        let screen = self
            .stream_selection
            .track()
            .filter(|_| !self.local_preview);
        let audio = screen
            .and(self.stream_selection.participant())
            .map(str::to_owned);
        let mut plan = if self.gallery || self.cameras_only() {
            let ids = self.visible_tiles().filter_map(|tile| match tile {
                Tile::Screen(s) if !self.stream_selection.dismissed(s) => Some(s.id.as_str()),
                Tile::Camera(c) if !self.camera_focus.dismissed(c) => Some(c.id.as_str()),
                _ => None,
            });
            let mut plan = WatchPlan::new(ids, None);
            if screen.is_some_and(|id| plan.contains(id)) {
                plan.audio_owner = audio;
            }
            plan
        } else {
            let focus = if self.camera_focus.participant().is_some() {
                self.camera_focus
                    .track()
                    .filter(|id| self.cameras.iter().any(|c| &c.id == id))
            } else {
                screen
            };
            let sidebar = self
                .cameras
                .iter()
                .filter(|c| !self.fullscreen && !self.camera_focus.dismissed(c));
            WatchPlan::with_spotlight(focus, sidebar.map(|c| c.id.as_str()), audio)
        };
        if self.connection != Connection::Connected {
            plan = WatchPlan::default();
        }
        if *self.backend.media.watching.borrow() != plan {
            *self.backend.media.selected_participant.lock() = plan.audio_owner.clone();
            self.screen_images.retain(|id, image| {
                if plan.contains(id) {
                    true
                } else {
                    cx.drop_image(image.clone(), None);
                    false
                }
            });
            self.camera_images.retain(|id, image| {
                if plan.contains(id)
                    || self
                        .camera_publishing
                        .as_ref()
                        .is_some_and(|(own, _)| own == id)
                {
                    true
                } else {
                    cx.drop_image(image.clone(), None);
                    false
                }
            });
            self.backend.media.watching.send_replace(plan);
        }
        self.sync_preview_enabled();
    }

    pub(super) fn sync_preview_enabled(&self) {
        let enabled = self.publishing.is_some()
            && (self.local_preview || self.gallery && self.own_screen_visible());
        if self.backend.media.preview.enabled() != enabled {
            self.backend.media.preview.set_enabled(enabled);
        }
    }

    pub(super) fn drop_screen_image(&mut self, id: &str, cx: &mut Context<Self>) {
        self.backend.media.screens.lock().remove(id);
        if let Some(image) = self.screen_images.remove(id) {
            cx.drop_image(image, None);
        }
    }

    pub(super) fn set_gallery(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.gallery = enabled;
        self.backend.media.gallery.store(enabled, Ordering::Relaxed);
        if enabled && self.local_preview {
            self.local_preview = false;
            self.sync_stream_selection(cx);
        }
        self.sync_camera_focus();
        self.sync_preview_enabled();
        if !enabled {
            self.backend.media.screens.lock().clear();
            for (_, image) in self.screen_images.drain() {
                cx.drop_image(image, None);
            }
        }
        self.controls_visible = true;
        self.ghost_visible = true;
        self.mouse_at = Instant::now();
        cx.notify();
    }

    fn gallery_screen_tile(
        &self,
        stream: Option<&RemoteStream>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = stream.map(|s| s.id.clone());
        let dismissed = stream.is_some_and(|s| self.stream_selection.dismissed(s));
        let active = id
            .as_deref()
            .is_some_and(|id| self.backend.media.selected_track.lock().as_deref() == Some(id));
        let title = stream
            .map(|s| s.title.clone())
            .unwrap_or_else(|| tr!(gallery.own_screen).into());
        let image = id
            .as_ref()
            .and_then(|id| self.screen_images.get(id))
            .or_else(|| {
                if id.is_none() {
                    self.local_preview_image.as_ref()
                } else {
                    None
                }
            });
        let tile = div()
            .id(SharedString::from(format!(
                "gallery-screen-{}",
                id.as_deref().unwrap_or("own")
            )))
            .map(keyboard_control)
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(if active { FG } else { CONTROL_LINE }))
            .bg(rgb(SUNK))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(FG)))
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| {
                    if let Some(id) = &id {
                        this.select_stream(Some(id.clone()), cx);
                    } else {
                        this.set_local_preview(true, cx);
                    }
                }
            }));
        let video = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .gap_2();
        let video = if let Some(image) = image {
            video.child(
                img(image.clone())
                    .size_full()
                    .min_h_0()
                    .rounded(px(8.))
                    .object_fit(ObjectFit::Contain),
            )
        } else {
            video
                .child(icon("icons/monitor.svg", 28., MUTED))
                .when(dismissed, |tile| tile.child(tr!(gallery.watch)))
        };
        tile.child(video)
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(44.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        if active {
                            "icons/volume.svg"
                        } else if id.is_none() {
                            "icons/mute.svg"
                        } else {
                            "icons/monitor.svg"
                        },
                        15.,
                        if active { FG } else { MUTED },
                    ))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(title))
                    .when_some(id.as_deref().filter(|_| !dismissed), |row, stream_id| {
                        row.child(self.stop_watching_button(stream_id, cx).h(px(32.)).px_2())
                    })
                    .child(
                        button_with_icon(
                            SharedString::from(format!(
                                "gallery-expand-{}",
                                id.as_deref().unwrap_or("own")
                            )),
                            "",
                            "icons/fullscreen.svg",
                            false,
                        )
                        .size(px(34.))
                        .px_0()
                        .bg(gpui::rgba(0))
                        .border_color(gpui::rgba(0))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Some(id) = &id {
                                    this.select_stream(Some(id.clone()), cx);
                                } else {
                                    this.set_local_preview(true, cx);
                                }
                                if !this.fullscreen {
                                    window.toggle_fullscreen();
                                    this.fullscreen = true;
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn gallery_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let total = self.tile_count();
        let count = page_range(self.gallery_page, total).len();
        if count == 0 {
            return session_view::empty_state(
                "icons/gallery.svg",
                tr!(gallery.empty),
                tr!(gallery.hint),
            )
            .into_any_element();
        }
        let columns = if count == 1 { 1 } else { 2 };
        let rows = count.div_ceil(columns);
        // Divide the actual remaining stage area after banners and controls.
        // Fullscreen controls are an overlay instead of a layout sibling.
        let mut grid = div()
            .id("video-gallery")
            .flex_1()
            .w_full()
            .min_h_0()
            .min_w_0()
            .p_3()
            .grid()
            .grid_cols(columns as u16)
            .grid_rows(rows as u16)
            .gap_3();
        for tile in self.visible_tiles() {
            grid = grid.child(match tile {
                Tile::Screen(s) => self.gallery_screen_tile(Some(s), cx),
                Tile::OwnScreen => self.gallery_screen_tile(None, cx),
                Tile::Camera(c) => self.camera_tile(
                    &c.id,
                    &c.title,
                    c.avatar_url.as_deref(),
                    false,
                    relative(1.),
                    cx,
                ),
                Tile::OwnCamera(id) => self.camera_tile(
                    id,
                    tr!(common.you),
                    self.account.as_ref().map(|a| a.avatar_url.as_str()),
                    true,
                    relative(1.),
                    cx,
                ),
            });
        }
        let pages = total.div_ceil(GALLERY_PAGE_SIZE);
        let page = self.gallery_page.min(pages - 1);
        div()
            .flex()
            .flex_col()
            .size_full()
            .when(self.fullscreen && self.controls_visible, |view| {
                view.pb(px(self.overlay_bottom(window) - 8.))
            })
            .child(grid)
            .when(pages > 1, |view| {
                view.child(
                    div()
                        .h(px(40.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .when(page > 0, |row| {
                            row.child(
                                quiet_button("gallery-prev", tr!(gallery.previous)).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.gallery_page = page - 1;
                                        cx.notify();
                                    }),
                                ),
                            )
                        })
                        .child(format!("{} / {}", page + 1, pages))
                        .when(page + 1 < pages, |row| {
                            row.child(quiet_button("gallery-next", tr!(gallery.next)).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.gallery_page = page + 1;
                                    cx.notify();
                                }),
                            ))
                        }),
                )
            })
            .into_any_element()
    }
}
