use crate::{
    capture::Source,
    icons::icon,
    session::{Backend, Command, Event, RemoteStream, VideoKind},
    sounds::{self, Cue},
};
use gpui::{div, img, prelude::*, px, rgb, svg, *};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use telinha_shared::{
    Avatar, AvatarUrl, CODE_ALPHABET, CODE_LENGTH, CallStatus, CallUnavailable, DiscordCall,
    Quality, RoomCode,
};

mod audio_selection;
mod cameras;
mod feedback;
mod gallery;
mod guest;
mod home;
mod people;
mod picker;
#[cfg(any(target_os = "windows", test))]
mod playback_power;
mod session_view;

const BG: u32 = 0x2A2C30;
const PANEL: u32 = 0x34373C;
const SUNK: u32 = 0x1D1F22;
const STAGE: u32 = 0x17181A;
const LINE: u32 = 0x4A4D54;
pub(crate) const FG: u32 = 0xF2F2F0;
const MUTED: u32 = 0xB9BDC4;
const CONTROL_LINE: u32 = 0x80858D;
const FOCUS: u32 = 0xA8CAFF;
const WARN: u32 = 0xE8B339;
const LIVE: u32 = 0xF0443A;
const LIVE_TEXT: u32 = 0xFF938B;
const DISCORD: u32 = 0x4B57D6;
const DISCORD_HOVER: u32 = 0x525EE4;
const DISCORD_PRESSED: u32 = 0x404BB9;

fn audio_application_key(
    application: &crate::audio::Application,
) -> audio_selection::ApplicationKey {
    audio_selection::ApplicationKey {
        window_id: application.window_id,
        process_id: application.process_id,
        created_at: application.created_at,
    }
}

#[derive(PartialEq)]
enum Connection {
    Home,
    Connecting,
    Connected,
}

#[derive(PartialEq)]
enum QualityMenu {
    Closed,
    Open,
    Changing,
}

// GPUI changes focus without scrolling an overflowing Div. Track each row
// as a group so the whole row stays visible, including nested controls.
#[derive(Default)]
struct FocusList {
    scroll: ScrollHandle,
    rows: RefCell<Vec<FocusHandle>>,
}

impl FocusList {
    fn row(&self, index: usize, cx: &App) -> Div {
        let mut rows = self.rows.borrow_mut();
        if rows.len() <= index {
            rows.resize_with(index + 1, || cx.focus_handle());
        }
        div()
            .track_focus(&rows[index])
            .min_w_0()
            .flex_shrink_0()
            .py(px(2.))
    }

    fn reveal(&self, window: &Window, cx: &App) {
        let rows = self.rows.borrow();
        if let Some(index) = rows.iter().position(|row| row.contains_focused(window, cx)) {
            self.scroll.scroll_to_item(index);
        }
    }
}

pub struct Telinha {
    backend: Backend,
    app_icon: crate::app_icon::State,
    update_state: crate::updates::State,
    update_installing: bool,
    generation: u64,
    connection: Connection,
    holiday: bool,
    focus: FocusHandle,
    entry_focus: FocusHandle,
    picker_focus: FocusHandle,
    popover_focus: FocusHandle,
    popover_trigger: Option<WeakFocusHandle>,
    call_list: FocusList,
    stream_list: FocusList,
    device_list: FocusList,
    settings_list: FocusList,
    input: String,
    code_error: Option<String>,
    cursor: usize,
    select_all: bool,
    guest_name: Option<String>,
    guest_prompt: Option<guest::GuestPrompt>,
    feedback: crate::feedback::State,
    feedback_dialog: Option<Entity<feedback::FeedbackDialog>>,
    feedback_subscription: Option<Subscription>,
    feedback_open: bool,
    room: Option<RoomCode>,
    error: Option<String>,
    notice: Option<(String, Instant)>,
    reconnecting: bool,
    participants: Vec<crate::participants::Person>,
    room_connections: usize,
    participants_open: bool,
    participants_scroll: ScrollHandle,
    streams: Vec<RemoteStream>,
    stream_selection: crate::stream_selection::Selection,
    screen_alerts: crate::stream_selection::ScreenAlerts,
    gallery: bool,
    gallery_page: usize,
    screen_images: HashMap<String, Arc<RenderImage>>,
    cameras: Vec<RemoteStream>,
    camera_images: HashMap<String, Arc<RenderImage>>,
    camera_focus: crate::stream_selection::Selection,
    camera_focus_title: String,
    camera_devices: Vec<crate::camera::Device>,
    camera_picker: bool,
    camera_loading: bool,
    camera_starting: bool,
    camera_request: u64,
    camera_error: Option<String>,
    camera_selected: Option<usize>,
    camera_publishing: Option<(String, String)>,
    image: Option<Arc<RenderImage>>,
    local_preview: bool,
    local_preview_image: Option<Arc<RenderImage>>,
    picker: bool,
    sources: Vec<Source>,
    selected_source: Option<usize>,
    source_tab_screen: bool,
    source_page: usize,
    loading_sources: bool,
    source_request: u64,
    source_previews: HashMap<usize, Arc<RenderImage>>,
    source_preview_done: HashSet<usize>,
    quality: Quality,
    picker_quality: Quality,
    quality_menu: QualityMenu,
    quality_status: Option<crate::adaptive::Status>,
    audio_sources: Vec<crate::audio::Application>,
    audio_selection: audio_selection::Selection,
    sharing_audio: audio_selection::Selection,
    audio_apps_open: bool,
    audio_app_page: usize,
    audio_search: String,
    audio_select_all: bool,
    audio_selection_warning: Option<&'static str>,
    publishing: Option<String>,
    starting: bool,
    fps: u64,
    volume: u8,
    previous_volume: u8,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging_volume: bool,
    fullscreen: bool,
    #[cfg(target_os = "windows")]
    playback_power: playback_power::Activity,
    controls_visible: bool,
    navigating_with_keyboard: bool,
    ghost_visible: bool,
    mouse_at: Instant,
    link_input: async_channel::Receiver<String>,
    account: Option<telinha_shared::UserProfile>,
    account_menu_open: bool,
    auth_generation: u64,
    auth_busy: bool,
    auth_error: Option<String>,
    pending_link: Option<String>,
    avatars: HashMap<AvatarUrl, Arc<RenderImage>>,
    avatar_requests: HashSet<AvatarUrl>,
    call_status: Option<CallStatus>,
    call_error: Option<String>,
    call_inflight: bool,
    next_call_check: Instant,
    auto_join: crate::discovery::AutoJoin,
}

impl Telinha {
    pub fn new(
        backend: Backend,
        link_input: async_channel::Receiver<String>,
        initial: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut app = Self {
            backend,
            app_icon: crate::app_icon::State::default(),
            update_state: crate::updates::State::Idle,
            update_installing: false,
            generation: 0,
            connection: Connection::Home,
            holiday: crate::home_logo::holiday_today(),
            focus: cx.focus_handle(),
            entry_focus: cx.focus_handle().tab_stop(true),
            picker_focus: cx.focus_handle(),
            popover_focus: cx.focus_handle(),
            popover_trigger: None,
            call_list: FocusList::default(),
            stream_list: FocusList::default(),
            device_list: FocusList::default(),
            settings_list: FocusList::default(),
            input: String::new(),
            code_error: None,
            cursor: 0,
            select_all: false,
            guest_name: crate::guest::load_name(),
            guest_prompt: None,
            feedback: crate::feedback::State::default(),
            feedback_dialog: None,
            feedback_subscription: None,
            feedback_open: false,
            room: None,
            error: std::env::var("TELINHA_UPDATE_ERROR").ok(),
            notice: None,
            reconnecting: false,
            participants: vec![],
            room_connections: 0,
            participants_open: false,
            participants_scroll: ScrollHandle::new(),
            streams: vec![],
            stream_selection: crate::stream_selection::Selection::default(),
            screen_alerts: Default::default(),
            gallery: false,
            gallery_page: 0,
            screen_images: HashMap::new(),
            cameras: vec![],
            camera_images: HashMap::new(),
            camera_focus: crate::stream_selection::Selection::default(),
            camera_focus_title: String::new(),
            camera_devices: vec![],
            camera_picker: false,
            camera_loading: false,
            camera_starting: false,
            camera_request: 0,
            camera_error: None,
            camera_selected: None,
            camera_publishing: None,
            image: None,
            local_preview: false,
            local_preview_image: None,
            picker: false,
            sources: vec![],
            selected_source: None,
            source_tab_screen: false,
            source_page: 0,
            loading_sources: false,
            source_request: 0,
            source_previews: HashMap::new(),
            source_preview_done: HashSet::new(),
            quality: Quality::FullHd30,
            picker_quality: Quality::FullHd30,
            quality_menu: QualityMenu::Closed,
            quality_status: None,
            audio_sources: vec![],
            sharing_audio: audio_selection::Selection::Off,
            audio_selection: if cfg!(target_os = "windows") {
                audio_selection::Selection::FollowWindow
            } else {
                audio_selection::Selection::Off
            },
            audio_apps_open: false,
            audio_app_page: 0,
            audio_search: String::new(),
            audio_select_all: false,
            audio_selection_warning: None,
            publishing: None,
            starting: false,
            fps: 0,
            volume: 75,
            previous_volume: 75,
            volume_bounds: Rc::new(Cell::new(Bounds::default())),
            dragging_volume: false,
            fullscreen: false,
            #[cfg(target_os = "windows")]
            playback_power: Default::default(),
            controls_visible: true,
            navigating_with_keyboard: false,
            ghost_visible: true,
            mouse_at: Instant::now(),
            link_input,
            account: None,
            account_menu_open: false,
            auth_generation: 1,
            auth_busy: true,
            auth_error: None,
            pending_link: initial,
            avatars: HashMap::new(),
            avatar_requests: HashSet::new(),
            call_status: None,
            call_error: None,
            call_inflight: false,
            next_call_check: Instant::now(),
            auto_join: crate::discovery::AutoJoin::default(),
        };
        // A button can be removed by navigation, a completed request or a
        // remote stream ending. Keep the next keystroke in this window.
        cx.on_focus_lost(window, |this, window, cx| {
            if this.guest_prompt.is_some() {
                window.focus(&this.entry_focus);
            } else if this.feedback_open
                && let Some(dialog) = &this.feedback_dialog
            {
                window.focus(&dialog.read(cx).focus);
            } else if this.audio_apps_open {
                window.focus(&this.entry_focus);
            } else if this.account_menu_open || this.quality_menu == QualityMenu::Open {
                window.focus(&this.popover_focus);
            } else if let Some(trigger) = this
                .popover_trigger
                .take()
                .and_then(|handle| handle.upgrade())
            {
                window.focus(&trigger);
            } else if this.picker || this.camera_picker {
                window.focus(&this.picker_focus);
            } else {
                window.focus(&this.focus);
            }
        })
        .detach();
        app.restore_account(cx);
        // Refresh even if the window is idle across midnight or wakes from sleep.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        let holiday = crate::home_logo::holiday_today();
                        if this.holiday != holiday {
                            this.holiday = holiday;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        // A single latest-frame slot gives bounded memory. No frames queue up
        // behind GPUI; the rendering cadence does not block Tokio or capture.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        app
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        while let Ok(reply) = self.backend.feedback.events.try_recv() {
            if let Some(dialog) = &self.feedback_dialog
                && dialog.read(cx).id() == reply.id
            {
                dialog.update(cx, |dialog, cx| dialog.completed(reply.result, cx));
            }
        }
        let status = self.backend.updates.lock().clone();
        if self.update_state != status {
            self.update_state = status;
            changed = true;
        }
        while let Ok(envelope) = self.backend.account.events.try_recv() {
            if envelope
                .generation
                .is_some_and(|generation| generation != self.auth_generation)
            {
                continue;
            }
            changed = true;
            match envelope.event {
                crate::account::Event::Browser(url) => cx.open_url(&url),
                crate::account::Event::Ready { user, save_token } => {
                    self.call_inflight = false;
                    self.next_call_check = Instant::now();
                    self.auth_error = None;
                    self.request_avatar(&user.avatar_url);
                    self.account = Some(user.clone());
                    if let Some(token) = save_token {
                        let save = cx.write_credentials(
                            &self.backend.account.credential_key,
                            &user.id,
                            token.as_bytes(),
                        );
                        let generation = self.auth_generation;
                        cx.spawn(async move |this, cx| {
                            let result = save.await;
                            let _ = this.update(cx, |this, cx| {
                                if this.auth_generation != generation {
                                    return;
                                }
                                this.auth_busy = false;
                                if result.is_err() {
                                    this.auth_error = Some(tr!(account.save_failed).into());
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    } else {
                        self.auth_busy = false;
                    }
                }
                crate::account::Event::SignedOut { clear_saved } => {
                    if self.auto_join.active.is_some() {
                        self.leave_session(cx);
                    }
                    self.call_status = None;
                    self.call_error = None;
                    self.call_inflight = false;
                    self.auto_join = crate::discovery::AutoJoin::default();
                    self.account = None;
                    self.account_menu_open = false;
                    self.auth_busy = false;
                    if clear_saved {
                        self.auth_busy = true;
                        let deletion = cx.delete_credentials(&self.backend.account.credential_key);
                        let generation = self.auth_generation;
                        cx.spawn(async move |this, cx| {
                            let result = deletion.await;
                            let _ = this.update(cx, |this, cx| {
                                if this.auth_generation != generation {
                                    return;
                                }
                                this.auth_busy = false;
                                if result
                                    .as_ref()
                                    .is_err_and(|error| !crate::account::credentials_missing(error))
                                {
                                    this.auth_error = Some(tr!(account.remove_failed).into());
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                }
                crate::account::Event::Error(message) => {
                    self.auth_busy = false;
                    self.auth_error = Some(message);
                }
                crate::account::Event::Call(status) => {
                    let calls = match &status {
                        CallStatus::InCall { call } => std::slice::from_ref(call),
                        CallStatus::Multiple { calls } => calls.as_slice(),
                        _ => &[],
                    };
                    for call in calls {
                        for peer in &call.participants {
                            self.request_avatar(&peer.avatar_url);
                        }
                    }
                    self.call_status = Some(status);
                    self.call_error = None;
                    self.call_inflight = false;
                    self.next_call_check = Instant::now() + Duration::from_secs(3);
                }
                crate::account::Event::CallError { message, retry_in } => {
                    self.call_status = None;
                    self.call_error = Some(message);
                    self.call_inflight = false;
                    self.next_call_check = Instant::now() + Duration::from_secs(retry_in);
                }
                crate::account::Event::Avatar {
                    url,
                    width,
                    height,
                    bgra,
                } => {
                    if let Some(pixels) = image::RgbaImage::from_raw(width, height, bgra) {
                        self.avatars
                            .insert(url, Arc::new(RenderImage::new([image::Frame::new(pixels)])));
                    }
                }
            }
        }
        if !self.auth_busy
            && self.account.is_some()
            && let Some(prompt) = self.guest_prompt.take()
        {
            self.start_room(prompt.code, None, cx);
            changed = true;
        }
        if !self.auth_busy
            && let Some(link) = self.pending_link.take()
        {
            self.open_link(&link, cx);
            changed = true;
        }
        while let Ok(link) = self.link_input.try_recv() {
            self.open_link(&link, cx);
            changed = true;
        }
        while let Ok(envelope) = self.backend.events.try_recv() {
            if envelope.generation != self.generation {
                if let Event::Connected(receipt) = envelope.event {
                    self.feedback.late_connected(envelope.generation, receipt);
                    changed = true;
                }
                continue;
            }
            changed = true;
            match envelope.event {
                Event::Connected(receipt) => {
                    let label = self
                        .auto_join
                        .active
                        .as_ref()
                        .filter(|call| {
                            self.room
                                .as_ref()
                                .is_some_and(|room| room.as_str() == call.room)
                        })
                        .map(|call| format!("#{} · {}", call.channel_name, call.guild_name))
                        .unwrap_or_else(|| tr!(stage.link_session).into());
                    self.feedback.connected(self.generation, receipt, label);
                    self.connection = Connection::Connected;
                    self.error = None;
                }
                Event::Disconnected => {
                    self.feedback.end(
                        self.generation,
                        crate::feedback::Reason::Disconnected,
                        Instant::now(),
                    );
                    self.participants.clear();
                    self.room_connections = 0;
                    self.participants_open = false;
                    self.connection = Connection::Home;
                    self.set_publishing(None);
                    self.starting = false;
                    self.close_source_picker(cx);
                    self.reconnecting = false;
                    self.streams.clear();
                    self.screen_alerts = Default::default();
                    self.reset_cameras(cx);
                    self.select_stream(None, cx);
                }
                Event::Error(message) => {
                    self.error = Some(message);
                    self.starting = false;
                    self.loading_sources = false;
                }
                Event::Notice(message) => self.toast(message),
                Event::Reconnecting(value) => {
                    self.reconnecting = value;
                    self.close_quality_menu();
                    self.screen_alerts = Default::default();
                }
                Event::Participants {
                    people,
                    connections,
                } => {
                    self.room_connections = connections;
                    self.picker_quality = self.picker_quality.for_room(connections);
                    for person in &people {
                        if let Some(profile) = &person.profile {
                            self.request_avatar(&profile.avatar_url);
                        }
                    }
                    self.participants = people;
                }
                Event::Sources {
                    request,
                    result,
                    audio_sources,
                } => {
                    if request != self.source_request || !self.picker {
                        continue;
                    }
                    self.loading_sources = false;
                    match result {
                        Ok(sources) => {
                            let previous = self
                                .selected_source
                                .and_then(|index| self.sources.get(index));
                            self.selected_source = picker::review_source(
                                previous,
                                &sources,
                                crate::capture::uses_system_picker(),
                            );
                            if previous.is_some() && self.selected_source.is_none() {
                                self.error = Some(tr!(picker.source_lost).into());
                            }
                            self.sources = sources;
                            self.audio_sources = audio_sources;
                            if !self.sources.iter().any(|source| {
                                source.kind == picker::source_kind(self.source_tab_screen)
                            }) {
                                self.source_tab_screen = self
                                    .sources
                                    .iter()
                                    .any(|source| source.kind == picker::source_kind(true));
                            }
                            self.update_audio_for_source();
                        }
                        Err(message) => {
                            self.error = Some(message);
                            self.sources.clear();
                            self.selected_source = None;
                            self.audio_sources.clear();
                        }
                    }
                    if self
                        .audio_selection
                        .refresh(self.audio_sources.iter().map(audio_application_key))
                    {
                        self.audio_selection_warning = Some(tr!(picker.app_exited));
                    }
                    if self.selected_source.is_none() {
                        self.audio_apps_open = false;
                    }
                }
                Event::SourcePreview {
                    request,
                    index,
                    image,
                } => {
                    if request != self.source_request
                        || !self.picker
                        || self.starting
                        || index >= self.sources.len()
                    {
                        continue;
                    }
                    self.source_preview_done.insert(index);
                    if let Some(image) = image {
                        let new = Arc::new(RenderImage::new([image::Frame::new(image)]));
                        if let Some(old) = self.source_previews.insert(index, new) {
                            cx.drop_image(old, None);
                        }
                    }
                }
                Event::StreamAdded(stream) => {
                    self.request_avatar(&stream.avatar_url);
                    let id = stream.id.clone();
                    if stream.kind == VideoKind::Camera {
                        if self.camera_focus.added(&stream) {
                            self.camera_focus_title = stream.title.clone();
                            self.sync_camera_focus();
                        }
                        if let Some(old) = self.cameras.iter_mut().find(|s| s.id == id) {
                            *old = stream;
                        } else {
                            self.cameras.push(stream);
                        }
                        continue;
                    }
                    let selected = self.stream_selection.added(&stream);
                    if let Some(old) = self.streams.iter_mut().find(|s| s.id == id) {
                        *old = stream;
                    } else {
                        self.streams.push(stream);
                    }
                    if selected {
                        self.sync_stream_selection(cx);
                    }
                }
                Event::StreamPaused(id) => {
                    self.drop_screen_image(&id, cx);
                    self.clear_camera_image(&id, cx);
                    if self.stream_selection.track() == Some(&id) {
                        self.sync_stream_selection(cx);
                    }
                }
                Event::StreamRemoved(id) => {
                    self.drop_screen_image(&id, cx);
                    self.cameras.retain(|s| s.id != id);
                    self.drop_camera_image(&id, cx);
                    let selected = self.stream_selection.removed(&id);
                    self.screen_alerts
                        .remove(&mut self.streams, &id, Instant::now());
                    if selected {
                        self.stream_selection.recover(&self.streams, &id);
                        self.sync_stream_selection(cx);
                    }
                }
                Event::ScreenStarted(participant) => {
                    if !self.reconnecting && self.screen_alerts.started(&self.streams, &participant)
                    {
                        sounds::play(Cue::Started, self.backend.volume.clone());
                    }
                }
                Event::Publishing(publication) => {
                    let name = publication.map(|(name, quality)| {
                        self.quality = quality;
                        self.sharing_audio = self.audio_selection;
                        self.close_source_picker(cx);
                        self.starting = false;
                        name
                    });
                    let had_preview = self.local_preview;
                    self.set_publishing(name);
                    self.sync_preview_enabled();
                    if had_preview && !self.local_preview {
                        self.sync_stream_selection(cx);
                    }
                }
                Event::QualityChanged(result) => {
                    self.quality_menu = QualityMenu::Closed;
                    match result {
                        Ok(quality) => {
                            self.quality = quality;
                            self.quality_status = None;
                            self.toast(tr!(stage.quality_changed, quality = quality.label()));
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Event::ScreenLimited => {
                    self.quality = Quality::FullHd30;
                    self.quality_status = None;
                    self.toast(tr!(stage.room_grew).into());
                }
                Event::CaptureFps(fps) => self.fps = fps,
                Event::QualityStatus(status) => self.quality_status = Some(status),
                Event::Cameras { request, result } => {
                    if request != self.camera_request || !self.camera_picker {
                        continue;
                    }
                    self.camera_loading = false;
                    match result {
                        Ok(devices) => {
                            self.camera_selected = (!devices.is_empty()).then_some(0);
                            self.camera_devices = devices;
                        }
                        Err(message) => self.camera_error = Some(message),
                    }
                }
                Event::CameraPublishing { request, stream } => {
                    if request != self.camera_request {
                        continue;
                    }
                    self.clear_own_camera(cx);
                    self.camera_starting = false;
                    if stream.is_some() {
                        self.camera_picker = false;
                    }
                    self.camera_publishing = stream;
                    self.refresh_own_camera_focus();
                }
                Event::CameraError { request, message } => {
                    if request != self.camera_request {
                        continue;
                    }
                    self.clear_own_camera(cx);
                    self.camera_starting = false;
                    self.camera_error = Some(message.clone());
                    if !self.camera_picker {
                        self.toast(message);
                    }
                }
            }
        }
        if self.account.is_some() && !self.auth_busy {
            if !self.call_inflight && Instant::now() >= self.next_call_check {
                self.call_inflight = self
                    .backend
                    .account
                    .commands
                    .send(crate::account::Command::Discover(self.auth_generation))
                    .is_ok();
                self.next_call_check = Instant::now() + Duration::from_secs(3);
            }
            if self
                .call_status
                .as_ref()
                .is_some_and(|status| self.auto_join.departed(status))
            {
                // A confirmed exit/move ends capture even while connecting or a picker is open.
                self.leave_session(cx);
                self.toast(tr!(app.left_call).into());
                changed = true;
            }
            if let Some(status) = &self.call_status
                && let Some(call) = self.auto_join.next(
                    status,
                    self.connection == Connection::Home,
                    self.connection == Connection::Connecting
                        || self.publishing.is_some()
                        || self.starting
                        || self.picker
                        || self.camera_publishing.is_some()
                        || self.camera_starting
                        || self.camera_picker,
                )
            {
                self.connect_call(call, cx);
                changed = true;
            }
        }
        if !self.reconnecting {
            for title in self.screen_alerts.finished(Instant::now()) {
                sounds::play(Cue::Stopped, self.backend.volume.clone());
                self.toast(tr!(stage.stopped, title = title));
                changed = true;
            }
        }
        self.refresh_watch_plan(cx);
        if self.local_preview || self.gallery && self.own_screen_visible() {
            if let Some(frame) = self.backend.media.preview.take()
                && let Some(buffer) =
                    image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
            {
                let new = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
                if let Some(old) = self.local_preview_image.replace(new) {
                    cx.drop_image(old, None);
                }
                changed = true;
            }
        } else if let Some(old) = self.local_preview_image.take() {
            cx.drop_image(old, None);
            changed = true;
        }
        let latest = self.backend.media.latest.lock().take();
        if let Some(frame) = latest
            && self.backend.media.selected_track.lock().as_deref() == Some(&frame.track)
            && let Some(buffer) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
        {
            let new = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
            if let Some(previous) = self.image.replace(new) {
                cx.drop_image(previous, None);
            }
            changed = true;
        }
        let screen_frames = std::mem::take(&mut *self.backend.media.screens.lock());
        for (id, frame) in screen_frames {
            if self.gallery
                && self.backend.media.watching.borrow().contains(&id)
                && let Some(buffer) =
                    image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
            {
                let new = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
                if let Some(previous) = self.screen_images.insert(id, new) {
                    cx.drop_image(previous, None);
                }
                changed = true;
            }
        }
        let camera_frames = std::mem::take(&mut *self.backend.media.cameras.lock());
        for (id, frame) in camera_frames {
            let known = self.backend.media.watching.borrow().contains(&id)
                || self
                    .camera_publishing
                    .as_ref()
                    .is_some_and(|(own, _)| own == &id);
            if known
                && let Some(buffer) =
                    image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
            {
                let new = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
                if let Some(previous) = self.camera_images.insert(id, new) {
                    cx.drop_image(previous, None);
                }
                changed = true;
            }
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(4))
        {
            self.notice = None;
            changed = true;
        }
        if self.fullscreen
            && self.controls_visible
            && !self.navigating_with_keyboard
            && self.quality_menu == QualityMenu::Closed
            && !self.dragging_volume
            && self.mouse_at.elapsed() >= Duration::from_secs(2)
        {
            self.controls_visible = false;
            changed = true;
        }
        if self.fullscreen
            && self.ghost_visible
            && !self.dragging_volume
            && self.mouse_at.elapsed().as_secs_f32() >= 5.0
        {
            self.ghost_visible = self.mouse_at.elapsed().as_secs_f32() < 5.35;
            changed = true;
        }
        self.present_feedback(cx);
        if changed {
            cx.notify();
        }
    }

    fn toast(&mut self, message: String) {
        self.notice = Some((message, Instant::now()));
    }
    fn open_link(&mut self, input: &str, cx: &mut Context<Self>) {
        if self.auth_busy {
            self.pending_link = Some(input.to_owned());
            return;
        }
        match RoomCode::from_input(input) {
            Ok(code) => self.connect(Some(code), cx),
            Err(e) => {
                self.error = Some(crate::locale::code_error(e));
                cx.notify();
            }
        }
    }
    fn connect(&mut self, invitation: Option<RoomCode>, cx: &mut Context<Self>) {
        if self.auth_busy || self.connection == Connection::Connecting {
            return;
        }
        self.auto_join.manual();
        self.connect_room(invitation, cx);
    }

    fn connect_call(&mut self, call: DiscordCall, cx: &mut Context<Self>) {
        if self.auth_busy || self.connection == Connection::Connecting {
            return;
        }
        match call.room.parse::<RoomCode>() {
            Ok(code) => {
                self.auto_join.enter(call);
                self.connect_room(Some(code), cx);
            }
            Err(_) => {
                self.call_error = Some(tr!(app.invalid_call).into());
                cx.notify();
            }
        }
    }

    fn connect_room(&mut self, invitation: Option<RoomCode>, cx: &mut Context<Self>) {
        if self.auth_busy || self.connection == Connection::Connecting {
            return;
        }
        if self.account.is_none() {
            self.ask_guest_name(invitation, cx);
            return;
        }
        self.start_room(invitation.unwrap_or_else(RoomCode::generate), None, cx);
    }

    fn start_room(&mut self, code: RoomCode, guest_name: Option<String>, cx: &mut Context<Self>) {
        self.feedback.end(
            self.generation,
            crate::feedback::Reason::Switched,
            Instant::now(),
        );
        self.participants.clear();
        self.room_connections = 0;
        self.participants_open = false;
        self.generation += 1;
        self.guest_prompt = None;
        self.account_menu_open = false;
        self.streams.clear();
        self.screen_alerts = Default::default();
        self.reset_cameras(cx);
        self.select_stream(None, cx);
        self.input = code.as_str().to_owned();
        self.cursor = self.input.len();
        self.select_all = false;
        self.code_error = None;
        self.room = Some(code.clone());
        let label = self
            .auto_join
            .active
            .as_ref()
            .filter(|call| call.room == code.as_str())
            .map(|call| format!("#{} · {}", call.channel_name, call.guild_name))
            .unwrap_or_else(|| tr!(stage.link_session).into());
        self.feedback.starting(self.generation, label);
        self.error = None;
        self.notice = None;
        self.connection = Connection::Connecting;
        self.close_source_picker(cx);
        self.set_publishing(None);
        self.starting = false;
        self.reconnecting = false;
        let _ = self.backend.commands.send(Command::Connect {
            generation: self.generation,
            code,
            guest_name,
        });
        cx.notify();
    }
    fn join(&mut self, cx: &mut Context<Self>) {
        match RoomCode::from_input(&self.input) {
            Ok(code) if self.code_error.is_none() => self.connect(Some(code), cx),
            Err(error) => {
                self.code_error = Some(crate::locale::code_error(error));
                cx.notify();
            }
            _ => {}
        }
    }
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_session(cx);
        self.exit_fullscreen(window, cx);
    }

    fn leave_session(&mut self, cx: &mut Context<Self>) {
        self.feedback.end(
            self.generation,
            crate::feedback::Reason::Left,
            Instant::now(),
        );
        self.guest_prompt = None;
        self.participants.clear();
        self.room_connections = 0;
        self.participants_open = false;
        self.auto_join.leave(self.call_status.as_ref());
        self.generation += 1;
        let _ = self.backend.commands.send(Command::Leave);
        self.connection = Connection::Home;
        self.close_source_picker(cx);
        self.set_publishing(None);
        self.starting = false;
        self.error = None;
        self.streams.clear();
        self.screen_alerts = Default::default();
        self.reset_cameras(cx);
        self.reconnecting = false;
        self.select_stream(None, cx);
        cx.notify();
    }
    fn set_publishing(&mut self, name: Option<String>) {
        self.quality_status = None;
        self.quality_menu = QualityMenu::Closed;
        if name.is_none() {
            self.local_preview = false;
            self.backend.media.preview.set_enabled(false);
        }
        if self.publishing.is_some() != name.is_some() {
            let cue = if name.is_some() {
                Cue::Started
            } else {
                Cue::Stopped
            };
            sounds::play(cue, self.backend.volume.clone());
        }
        self.publishing = name;
    }

    fn select_stream(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        // A click can arrive after its card was removed. Keep the current choice
        // instead of resetting ownership and letting the next event pick a stream.
        let stream = match &id {
            Some(id) => match self.streams.iter().find(|s| &s.id == id).cloned() {
                Some(stream) => Some(stream),
                None => return,
            },
            None => None,
        };
        if id.is_none() {
            self.gallery_page = 0;
        }
        self.set_gallery(false, cx);
        self.clear_camera_focus();
        self.local_preview = false;
        self.backend.media.preview.set_enabled(false);
        if let Some(image) = self.local_preview_image.take() {
            cx.drop_image(image, None);
        }
        self.stream_selection.choose(stream.as_ref());
        self.sync_stream_selection(cx);
    }

    fn stop_watching(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stream) = self.streams.iter().find(|stream| stream.id == id) {
            let selected = self.stream_selection.participant() == Some(&stream.participant);
            self.stream_selection.stop(stream);
            if selected {
                self.sync_stream_selection(cx);
            }
            self.drop_screen_image(id, cx);
        } else if let Some(camera) = self.cameras.iter().find(|camera| camera.id == id) {
            self.camera_focus.stop(camera);
            self.sync_camera_focus();
            self.clear_camera_image(id, cx);
        } else {
            return;
        }
        if !self.gallery && self.fullscreen {
            self.exit_fullscreen(window, cx);
        }
        self.refresh_watch_plan(cx);
        cx.notify();
    }

    fn stop_watching_button(&self, id: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = id.to_owned();
        button_with_icon(
            SharedString::from(format!("stop-watching-{id}")),
            tr!(stage.stop_watching),
            "icons/close.svg",
            false,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.stop_watching(&id, window, cx);
        }))
    }

    fn sync_stream_selection(&mut self, cx: &mut Context<Self>) {
        let track = if self.local_preview {
            None
        } else {
            self.stream_selection.track().map(str::to_owned)
        };
        let participant = track
            .as_ref()
            .and(self.stream_selection.participant())
            .map(str::to_owned);
        *self.backend.media.selected_track.lock() = track;
        *self.backend.media.selected_participant.lock() = participant;
        self.backend.media.latest.lock().take();
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None);
        }
        cx.notify();
    }
    fn clear_source_previews(&mut self, cx: &mut Context<Self>) {
        self.source_request += 1;
        self.source_preview_done.clear();
        for (_, image) in self.source_previews.drain() {
            cx.drop_image(image, None);
        }
        let _ = self.backend.commands.send(Command::StopSourcePreviews);
    }
    fn set_local_preview(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled {
            self.set_gallery(false, cx);
            self.clear_camera_focus();
        }
        self.local_preview = enabled && self.publishing.is_some();
        self.sync_preview_enabled();
        if let Some(image) = self.local_preview_image.take() {
            cx.drop_image(image, None);
        }
        self.sync_stream_selection(cx);
    }
    fn close_source_picker(&mut self, cx: &mut Context<Self>) {
        self.clear_source_previews(cx);
        self.picker = false;
        self.loading_sources = false;
        self.sources.clear();
        self.selected_source = None;
        self.source_tab_screen = false;
        self.source_page = 0;
        self.audio_sources.clear();
        self.audio_selection = if cfg!(target_os = "windows") {
            audio_selection::Selection::FollowWindow
        } else {
            audio_selection::Selection::Off
        };
        self.audio_apps_open = false;
        self.audio_app_page = 0;
        self.audio_search.clear();
        self.audio_selection_warning = None;
    }
    fn close_quality_menu(&mut self) {
        if self.quality_menu == QualityMenu::Open {
            self.quality_menu = QualityMenu::Closed;
        }
    }

    fn select_quality(&mut self, quality: Quality, cx: &mut Context<Self>) {
        if self.starting || quality.for_room(self.room_connections) != quality {
            return;
        }
        if self.picker {
            self.picker_quality = quality;
        } else if self.quality_menu == QualityMenu::Open && self.publishing.is_some() {
            self.close_quality_menu();
            if !self.reconnecting && quality != self.quality {
                self.error = None;
                if self
                    .backend
                    .commands
                    .send(Command::SetQuality(quality))
                    .is_ok()
                {
                    self.quality_menu = QualityMenu::Changing;
                } else {
                    self.error = Some(tr!(session.disconnected).into());
                }
            }
        }
        cx.notify();
    }

    fn choose_source(&mut self, cx: &mut Context<Self>) {
        if self.starting || self.loading_sources || self.quality_menu == QualityMenu::Changing {
            return;
        }
        self.close_quality_menu();
        if self.picker {
            self.clear_source_previews(cx);
        } else {
            self.close_source_picker(cx);
            self.picker_quality = self.quality.for_room(self.room_connections);
            if self.publishing.is_some() {
                self.audio_selection = self.sharing_audio;
            }
        }
        self.camera_picker = false;
        self.picker = true;
        self.loading_sources = true;
        self.error = None;
        let _ = self.backend.commands.send(Command::Sources {
            generation: self.generation,
            request: self.source_request,
        });
        cx.notify();
    }
    fn selected_audio_application(&self) -> Option<&crate::audio::Application> {
        if !cfg!(target_os = "windows") || self.loading_sources {
            return None;
        }
        let shared_window = self
            .selected_source
            .and_then(|index| self.sources.get(index))
            .filter(|source| source.supports_audio())
            .and_then(|source| source.id);
        let key = self.audio_selection.resolve(
            shared_window,
            self.audio_sources.iter().map(audio_application_key),
        )?;
        self.audio_sources
            .iter()
            .find(|application| audio_application_key(application) == key)
    }
    fn audio_selection_ready(&self) -> bool {
        !cfg!(target_os = "windows")
            || matches!(
                self.audio_selection,
                audio_selection::Selection::Off | audio_selection::Selection::Desktop
            )
            || self.selected_audio_application().is_some()
    }
    fn update_audio_for_source(&mut self) {
        if cfg!(target_os = "windows")
            && self
                .selected_source
                .and_then(|i| self.sources.get(i))
                .is_some_and(|s| !s.supports_audio())
            && self.audio_selection.select_display()
        {
            self.audio_selection_warning = Some(tr!(picker.display_audio));
        }
    }
    fn share(&mut self, cx: &mut Context<Self>) {
        if !self.can_share() {
            return;
        }
        if let Some(source) = self
            .selected_source
            .and_then(|index| self.sources.get(index))
            .cloned()
        {
            self.starting = true;
            self.error = None;
            let _ = self.backend.commands.send(Command::StopSourcePreviews);
            let _ = self.backend.commands.send(Command::Share {
                audio: if cfg!(target_os = "windows")
                    && self.audio_selection == audio_selection::Selection::Desktop
                {
                    Some(crate::audio::Source::Desktop)
                } else {
                    self.selected_audio_application()
                        .cloned()
                        .map(crate::audio::Source::Application)
                },
                source,
                quality: self.picker_quality,
            });
        }
        cx.notify();
    }
    fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.auth_busy {
            return;
        }
        self.auth_generation += 1;
        self.auth_busy = true;
        self.auth_error = None;
        let _ = self
            .backend
            .account
            .commands
            .send(crate::account::Command::Begin(self.auth_generation));
        cx.notify();
    }
    fn set_volume(&mut self, value: u8, cx: &mut Context<Self>) {
        self.volume = value.min(100);
        if self.volume > 0 {
            self.previous_volume = self.volume;
        }
        self.backend
            .volume
            .store((self.volume as f32 / 100.).to_bits(), Ordering::Relaxed);
        cx.notify();
    }
    fn volume_at(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.volume_bounds.get();
        if bounds.size.width > px(0.) {
            let position = f32::from(x - bounds.origin.x) / f32::from(bounds.size.width);
            self.set_volume((position.clamp(0., 1.) * 100.).round() as u8, cx);
        }
    }
    fn copy(&mut self, link: bool, cx: &mut Context<Self>) {
        if let Some(code) = &self.room {
            cx.write_to_clipboard(ClipboardItem::new_string(if link {
                code.invite_url()
            } else {
                code.grouped()
            }));
            self.toast(
                if link {
                    tr!(app.link_copied)
                } else {
                    tr!(app.code_copied)
                }
                .into(),
            );
            cx.notify();
        }
    }
    fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        match text.as_deref().map(RoomCode::from_input) {
            Some(Ok(code)) => {
                self.input = code.as_str().to_owned();
                self.cursor = self.input.len();
                self.code_error = None;
                self.select_all = false;
                self.error = None;
            }
            other => {
                self.select_all = true;
                self.code_error = Some(match other {
                    Some(Err(error)) => crate::locale::code_error(error),
                    _ => tr!(home.empty_paste).into(),
                });
            }
        }
        cx.notify();
    }
    fn focus_popover(&mut self, window: &mut Window, cx: &App) {
        self.popover_trigger = window.focused(cx).map(|handle| handle.downgrade());
        window.focus(if self.audio_apps_open {
            &self.entry_focus
        } else {
            &self.popover_focus
        });
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.fullscreen {
            self.mouse_at = Instant::now();
            self.controls_visible = true;
            self.ghost_visible = true;
            cx.notify();
        }
        if self.feedback_open && self.feedback_dialog.is_some() && self.guest_prompt.is_none() {
            return;
        }
        let key = &event.keystroke;
        let in_menu = self.guest_prompt.is_none()
            && (self.audio_apps_open
                || self.account_menu_open
                || self.quality_menu == QualityMenu::Open);
        if move_tab(key, window, cx, in_menu.then_some(&self.popover_focus)) {
            self.navigating_with_keyboard = true;
            self.participants_open = false;
            if !in_menu {
                if self.connection == Connection::Home {
                    self.call_list.reveal(window, cx);
                } else if self.camera_picker {
                    self.device_list.reveal(window, cx);
                } else if self.picker {
                    self.settings_list.reveal(window, cx);
                } else {
                    self.stream_list.reveal(window, cx);
                }
            }
            cx.notify();
            return;
        }
        if self.guest_prompt.is_some() {
            self.guest_key(event, window, cx);
            return;
        }
        if self.picker && self.audio_apps_open {
            if key.key == "escape" {
                self.audio_apps_open = false;
                cx.notify();
            } else if self.entry_focus.is_focused(window) {
                self.audio_search_key(key, cx);
            }
            return;
        }
        if self.participants_open && self.scroll_people(key, cx) {
            return;
        }
        if key.key == "escape" {
            if self.quality_menu == QualityMenu::Open {
                self.close_quality_menu();
            } else if self.participants_open {
                self.participants_open = false;
            } else if self.account_menu_open {
                self.account_menu_open = false;
            } else if self.camera_picker {
                self.stop_camera(cx);
            } else if self.picker
                && !self.starting
                && self.selected_source.is_some()
                && !crate::capture::uses_system_picker()
            {
                self.back_to_sources(cx);
            } else if self.picker {
                self.cancel_picker(cx);
            } else if self.fullscreen {
                self.exit_fullscreen(window, cx);
            } else if self.connection == Connection::Connecting {
                self.leave(window, cx);
            }
            cx.notify();
            return;
        }
        if self.connection != Connection::Home || in_menu {
            return;
        }
        if key.modifiers.control || key.modifiers.platform {
            match key.key.as_str() {
                "v" => {
                    window.focus(&self.entry_focus);
                    self.paste(cx);
                }
                "a" => {
                    window.focus(&self.entry_focus);
                    self.select_all = true;
                    cx.notify();
                }
                "n" => self.connect(None, cx),
                _ => {}
            }
            return;
        }
        // Focused GPUI controls already activate on Enter/Space key-up.
        // Don't submit a second action or edit the code behind a menu.
        if !self.entry_focus.is_focused(window) {
            if !self.focus.is_focused(window)
                || !key
                    .key_char
                    .as_deref()
                    .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric())
            {
                return;
            }
            window.focus(&self.entry_focus);
        }
        match key.key.as_str() {
            "enter" if !self.auth_busy => self.join(cx),
            "left" => {
                self.cursor = self.cursor.saturating_sub(1);
                self.select_all = false;
            }
            "right" => {
                self.cursor = (self.cursor + 1).min(self.input.len());
                self.select_all = false;
            }
            "home" | "end" => {
                self.cursor = if key.key == "home" {
                    0
                } else {
                    self.input.len()
                };
                self.select_all = false;
            }
            "backspace" | "delete" => {
                if self.select_all {
                    self.input.clear();
                    self.cursor = 0;
                    self.select_all = false;
                } else if key.key == "backspace" && self.cursor > 0 {
                    self.cursor -= 1;
                    if self.cursor < self.input.len() {
                        self.input.remove(self.cursor);
                    }
                } else if key.key == "delete" && self.cursor < self.input.len() {
                    self.input.remove(self.cursor);
                }
                self.code_error = None;
            }
            _ => {
                if let Some(character) = key
                    .key_char
                    .as_deref()
                    .filter(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric())
                {
                    if self.select_all {
                        self.input.clear();
                        self.cursor = 0;
                        self.select_all = false;
                    }
                    let character = character.to_ascii_lowercase();
                    if self.cursor < self.input.len() {
                        self.input
                            .replace_range(self.cursor..self.cursor + 1, &character);
                    } else if self.input.len() < CODE_LENGTH {
                        self.input.push_str(&character);
                    }
                    self.cursor = (self.cursor + 1).min(CODE_LENGTH);
                    self.code_error = None;
                }
            }
        }
        cx.notify();
    }

    fn restore_account(&mut self, cx: &mut Context<Self>) {
        let read = cx.read_credentials(&self.backend.account.credential_key);
        let generation = self.auth_generation;
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.auth_generation != generation {
                    return;
                }
                match result {
                    Ok(Some((_, token))) => {
                        if let Ok(token) = String::from_utf8(token) {
                            let _ = this
                                .backend
                                .account
                                .commands
                                .send(crate::account::Command::Restore(generation, token));
                        } else {
                            this.auth_busy = false;
                        }
                    }
                    Ok(None) => this.auth_busy = false,
                    Err(error) if crate::account::credentials_missing(&error) => {
                        this.auth_busy = false;
                    }
                    Err(_) => {
                        this.auth_busy = false;
                        this.auth_error = Some(tr!(account.read_failed).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_avatar(&mut self, avatar: &Avatar) {
        if let Avatar::Valid(url) = avatar
            && self.avatar_requests.len() < 128
            && self.avatar_requests.insert(url.clone())
        {
            let _ = self
                .backend
                .account
                .commands
                .send(crate::account::Command::Avatar(url.clone()));
        }
    }

    fn avatar(&self, avatar: &Avatar, name: &str, size: f32) -> AnyElement {
        let frame = div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .overflow_hidden()
            .bg(rgb(PANEL))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(size * 0.44));
        let image = match avatar {
            Avatar::Valid(url) => self.avatars.get(url),
            Avatar::Invalid => None,
        };
        if let Some(image) = image {
            frame
                .child(
                    img(image.clone())
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element()
        } else {
            frame
                .child(
                    name.chars()
                        .next()
                        .unwrap_or('t')
                        .to_uppercase()
                        .to_string(),
                )
                .into_any_element()
        }
    }

    fn own_avatar(&self) -> &Avatar {
        self.account
            .as_ref()
            .map_or(&Avatar::Invalid, |account| &account.avatar_url)
    }

    fn account_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div().relative().flex().items_center().gap_3();
        if let Some(user) = &self.account {
            row = row.child(
                div()
                    .id("account-menu-trigger")
                    .map(keyboard_control)
                    .h(px(36.))
                    .pl(px(4.))
                    .pr_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_full()
                    .cursor_pointer()
                    .when(self.account_menu_open, |trigger| trigger.bg(rgb(PANEL)))
                    .hover(|style| style.bg(rgb(PANEL)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.participants_open = false;
                        this.close_quality_menu();
                        this.audio_apps_open = false;
                        this.account_menu_open = !this.account_menu_open;
                        if this.account_menu_open {
                            this.focus_popover(window, cx);
                        }
                        cx.notify();
                    }))
                    .child(self.avatar(&user.avatar_url, &user.display_name, 28.))
                    .child(
                        div()
                            .max_w(px(136.))
                            .truncate()
                            .text_sm()
                            .child(user.display_name.clone()),
                    )
                    .child(icon("icons/chevron.svg", 12., MUTED)),
            );
            if self.account_menu_open {
                let can_logout = self.connection == Connection::Home && !self.auth_busy;
                let menu = div()
                    .id("account-menu")
                    .track_focus(&self.popover_focus)
                    .absolute()
                    .top(px(42.))
                    .right_0()
                    .w(px(224.))
                    .p_1()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(SUNK))
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .mb_1()
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(format!("@{}", user.username)),
                    )
                    .child(
                        div()
                            .id("discord-logout")
                            .when(can_logout, keyboard_control)
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .text_sm()
                            .child(if self.auth_busy {
                                tr!(account.connecting)
                            } else {
                                tr!(account.logout)
                            })
                            .when(can_logout, |item| {
                                item.cursor_pointer()
                                    .hover(|style| style.bg(rgb(PANEL)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.account_menu_open = false;
                                        this.auth_generation += 1;
                                        this.auth_busy = true;
                                        this.auth_error = None;
                                        let _ = this.backend.account.commands.send(
                                            crate::account::Command::Logout(this.auth_generation),
                                        );
                                        cx.notify();
                                    }))
                            })
                            .when(!can_logout, |item| item.text_color(rgb(MUTED))),
                    )
                    .when(self.connection != Connection::Home, |menu| {
                        menu.child(
                            div()
                                .px_3()
                                .pb_2()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(tr!(account.leave_first)),
                        )
                    })
                    .when(!can_logout, |menu| {
                        menu.child(
                            quiet_button("close-account", tr!(common.close))
                                .w_full()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.account_menu_open = false;
                                    cx.notify();
                                })),
                        )
                    });
                row = row.child(deferred(menu).with_priority(1));
            }
        } else if self.auth_busy {
            row = row
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(tr!(account.connecting)),
                )
                .child(
                    button("discord-cancel", tr!(common.cancel), false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.auth_generation += 1;
                            // Wait for cancellation before connecting as a guest: an
                            // authorization response may already be queued by Tokio.
                            this.auth_busy = true;
                            this.auth_error = None;
                            let _ = this
                                .backend
                                .account
                                .commands
                                .send(crate::account::Command::Cancel(this.auth_generation));
                            cx.notify();
                        },
                    )),
                );
        }
        row.into_any_element()
    }

    fn call_notice(&self) -> Option<AnyElement> {
        self.auto_join.active.as_ref()?;
        if self.call_error.is_some()
            || matches!(
                self.call_status,
                None | Some(CallStatus::Unavailable { .. })
            )
        {
            Some(banner(tr!(app.call_retry), false).into_any_element())
        } else {
            None
        }
    }

    fn update_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = match &self.update_state {
            crate::updates::State::Idle => return None,
            crate::updates::State::Downloading { version, percent } => {
                tr!(updates.downloading, version = version, percent = percent)
            }
            crate::updates::State::Ready(prepared) => {
                if self.connection == Connection::Home {
                    tr!(updates.ready, version = prepared.version)
                } else {
                    tr!(updates.leave_first, version = prepared.version)
                }
            }
        };
        let mut row = div()
            .flex_shrink_0()
            .px_6()
            .py_2()
            .bg(rgb(PANEL))
            .flex()
            .items_center()
            .gap_4()
            .child(div().flex_1().min_w_0().text_sm().child(text));
        if let crate::updates::State::Ready(_) = &self.update_state {
            let enabled = self.connection == Connection::Home && !self.update_installing;
            row = row.child(
                button_with_icon(
                    "apply-update",
                    tr!(updates.restart),
                    "icons/refresh.svg",
                    true,
                )
                .when(!enabled, disabled_button)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.connection != Connection::Home || this.update_installing {
                        return;
                    }
                    if let crate::updates::State::Ready(prepared) = this.update_state.clone() {
                        this.update_installing = true;
                        match crate::updates::launch(&prepared) {
                            Ok(()) => cx.quit(),
                            Err(error) => {
                                this.update_installing = false;
                                this.error = Some(error.to_string());
                                cx.notify();
                            }
                        }
                    }
                })),
            );
        }
        Some(row.into_any_element())
    }
}

impl Focusable for Telinha {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for Telinha {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.fullscreen && self.connection != Connection::Connected {
            self.exit_fullscreen(window, cx);
        }
        self.app_icon.update(
            self.publishing.is_some() || self.camera_publishing.is_some(),
            window,
        );
        window.set_window_title(
            if self.publishing.is_some() || self.camera_publishing.is_some() {
                tr!(app.live_title)
            } else {
                "telinha"
            },
        );
        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(FG))
            .text_size(px(14.))
            .font_family(if cfg!(target_os = "windows") {
                "Segoe UI"
            } else {
                "Helvetica Neue"
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.fullscreen {
                        this.mouse_at = Instant::now();
                        this.controls_visible = true;
                        this.ghost_visible = true;
                        cx.notify();
                    }
                    if this.account_menu_open
                        || this.participants_open
                        || this.audio_apps_open
                        || this.quality_menu == QualityMenu::Open
                    {
                        this.close_quality_menu();
                        this.account_menu_open = false;
                        this.participants_open = false;
                        this.audio_apps_open = false;
                        this.popover_trigger = None;
                        cx.notify();
                    }
                }),
            )
            .capture_any_mouse_up(cx.listener(|this, _, _, _| this.dragging_volume = false))
            .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                if this.fullscreen {
                    this.mouse_at = Instant::now();
                    this.controls_visible = true;
                    this.ghost_visible = true;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.mouse_at = Instant::now();
                this.navigating_with_keyboard = false;
                if this.dragging_volume {
                    if event.pressed_button == Some(MouseButton::Left) {
                        this.volume_at(event.position.x, cx);
                    } else {
                        this.dragging_volume = false;
                    }
                }
                if this.fullscreen && (!this.controls_visible || !this.ghost_visible) {
                    this.controls_visible = true;
                    this.ghost_visible = true;
                    cx.notify();
                }
            }));
        if !self.fullscreen {
            if self.connection == Connection::Connected {
                root = root.child(self.top(cx));
            } else {
                root = root.child(
                    div()
                        .h(px(60.))
                        .px_6()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(crate::home_logo::wordmark(88., self.holiday))
                        .child(div().flex_1())
                        .when(
                            self.connection == Connection::Home && self.guest_prompt.is_none(),
                            |row| row.children(home::community_button()),
                        )
                        .child(self.account_bar(cx)),
                );
            }
        }
        if self.reconnecting {
            root = root.child(banner(tr!(app.reconnecting), true));
        }
        if !self.fullscreen
            && let Some(update) = self.update_banner(cx)
        {
            root = root.child(update);
        }
        if self.feedback_dialog.is_some() && !self.feedback_open && self.guest_prompt.is_none() {
            root = root.child(self.feedback_banner(cx));
        }
        if let Some(error) = &self.error {
            root = root.child(banner(error, true));
        }
        if let Some(error) = &self.auth_error {
            root = root.child(banner(error, true));
        }
        if let Some(prompt) = &mut self.guest_prompt {
            if prompt.focus_requested {
                window.focus(&self.entry_focus);
                prompt.focus_requested = false;
            }
            root = root.child(self.guest_form(cx));
        } else {
            match self.connection {
                Connection::Home => root = root.child(self.home(window, cx)),
                Connection::Connecting => {
                    root = root.child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_5()
                            .child(
                                div()
                                    .size(px(64.))
                                    .rounded(px(16.))
                                    .bg(rgb(SUNK))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("icons/link.svg", 28., MUTED)),
                            )
                            .child(
                                div()
                                    .text_size(px(24.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr!(app.joining)),
                            )
                            .child(div().text_color(rgb(MUTED)).child(tr!(app.preparing)))
                            .child(quiet_button("cancel-connect", tr!(common.cancel)).on_click(
                                cx.listener(|this, _, window, cx| this.leave(window, cx)),
                            )),
                    );
                }
                Connection::Connected => {
                    if !self.fullscreen
                        && let Some(notice) = self.call_notice()
                    {
                        root = root.child(notice);
                    }
                    if self.camera_picker {
                        root = root.child(self.camera_picker(cx));
                    } else if self.picker {
                        root = root.child(self.picker(window, cx));
                    } else {
                        #[cfg(target_os = "windows")]
                        if self.fullscreen
                            && !self.reconnecting
                            && !self.feedback_open
                            && self.playback_power.due(Instant::now())
                        {
                            let frames = self.visible_video_frames();
                            self.playback_power.present(window, frames);
                        }
                        root = root.child(self.stage(window, cx));
                        if !self.fullscreen {
                            root = root.child(self.controls(window, cx));
                        }
                    }
                }
            }
        }
        if self.connection == Connection::Connected
            && self.publishing.is_some()
            && !self.fullscreen
            && !self.picker
            && !self.camera_picker
            && self.quality_menu == QualityMenu::Closed
            && !self.reconnecting
            && self.guest_prompt.is_none()
            && self.feedback_dialog.is_none()
            && self.notice.is_none()
            && self.feedback.can_prompt_sharing(self.generation)
        {
            root = root.child(deferred(self.sharing_feedback_card(window, cx)).with_priority(1));
        }
        if let Some((notice, _)) = &self.notice {
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(self.overlay_bottom(window)))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_3()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(rgb(LINE))
                                .bg(rgb(SUNK))
                                .shadow_lg()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .child(icon("icons/check.svg", 16., FG))
                                .child(notice.clone()),
                        ),
                )
                .with_priority(2),
            );
        }
        if self.feedback_open
            && self.guest_prompt.is_none()
            && let Some(dialog) = &self.feedback_dialog
        {
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(rgba(0x101114CC))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .p_6()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(dialog.clone()),
                )
                .with_priority(5),
            );
        }
        root
    }
}

// GPUI synthesizes a click for Enter and Space on focused elements.
fn keyboard_control(control: Stateful<Div>) -> Stateful<Div> {
    control.tab_index(0).focus(focus_style)
}

fn focus_style(style: StyleRefinement) -> StyleRefinement {
    style.shadow(vec![BoxShadow {
        color: rgb(FOCUS).into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
    }])
}

fn disabled_button(button: Stateful<Div>) -> Stateful<Div> {
    button.tab_stop(false).cursor_default().opacity(0.6)
}

fn move_tab(
    key: &Keystroke,
    window: &mut Window,
    cx: &mut App,
    scope: Option<&FocusHandle>,
) -> bool {
    if key.key != "tab" || key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
        return false;
    }
    let mut first = None;
    loop {
        if key.modifiers.shift {
            window.focus_prev();
        } else {
            window.focus_next();
        }
        if scope.is_none_or(|handle| handle.contains_focused(window, cx)) {
            break;
        }
        // Popovers can be painted after the rest of the window. Keep Tab
        // inside a modal even when the tab order wraps through the stage.
        let current = window.focused(cx);
        if current == first {
            if let Some(handle) = scope {
                window.focus(handle);
            }
            break;
        }
        if first.is_none() {
            first = current;
        }
    }
    cx.stop_propagation();
    window.prevent_default();
    true
}

fn button_base(id: impl Into<ElementId>, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .map(keyboard_control)
        .h(px(40.))
        .flex_shrink_0()
        .px_4()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(if primary { FG } else { CONTROL_LINE }))
        .bg(rgb(if primary { FG } else { BG }))
        .text_color(rgb(if primary { 0x1B1C1F } else { FG }))
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
}
fn standard_button(id: impl Into<ElementId>, primary: bool) -> Stateful<Div> {
    button_base(id, primary)
        .hover(move |style| style.bg(rgb(if primary { 0xDCDDDA } else { PANEL })))
        .active(move |style| style.bg(rgb(if primary { 0xC9CBC8 } else { SUNK })))
}
fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    standard_button(id, primary).child(label.into())
}
fn button_with_icon(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    path: &'static str,
    primary: bool,
) -> Stateful<Div> {
    button_with_colored_icon(
        id,
        label,
        path,
        primary,
        if primary { 0x1B1C1F } else { FG },
    )
}
fn button_with_colored_icon(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    path: &'static str,
    primary: bool,
    color: u32,
) -> Stateful<Div> {
    standard_button(id, primary)
        .text_color(rgb(color))
        .child(icon(path, 16., color))
        .child(label.into())
}
fn quiet_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button_base(id, false)
        .border_color(gpui::rgba(0))
        .bg(gpui::rgba(0))
        .text_color(rgb(MUTED))
        .hover(|style| style.bg(rgb(PANEL)).text_color(rgb(FG)))
        .active(|style| style.bg(rgb(SUNK)))
        .child(label.into())
}
fn discord_button(label: &'static str) -> Stateful<Div> {
    button_base("home-discord-login", true)
        .h(px(48.))
        .px_6()
        .text_size(px(15.))
        .bg(rgb(DISCORD))
        .border_color(rgb(DISCORD))
        .text_color(rgb(0xFFFFFF))
        .hover(|style| style.bg(rgb(DISCORD_HOVER)))
        .active(|style| style.bg(rgb(DISCORD_PRESSED)))
        .child(icon("icons/arrow.svg", 16., 0xFFFFFF))
        .child(label)
}
fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(32.))
        .line_height(px(39.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}
fn mono() -> &'static str {
    if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "Menlo"
    }
}
fn live_badge() -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .h(px(30.))
        .rounded(px(6.))
        .bg(gpui::rgba(0xF0443A24))
        .text_color(rgb(LIVE_TEXT))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().size(px(6.)).rounded_full().bg(rgb(LIVE)))
        .child(tr!(app.live))
}
fn banner(message: &str, warning: bool) -> Div {
    div()
        .mx_4()
        .mb_2()
        .px_4()
        .py_3()
        .rounded(px(6.))
        .bg(rgb(SUNK))
        .text_color(rgb(if warning { WARN } else { FG }))
        .text_sm()
        .child(message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    // Relative luminance of opaque sRGB colors, per WCAG 2.
    fn luminance(rgb: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((rgb >> shift) & 0xff) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    #[test]
    fn text_and_focus_indicators_have_sufficient_contrast() {
        let check = |fg, bg, minimum| {
            let a = luminance(fg);
            let b = luminance(bg);
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(
                ratio >= minimum,
                "#{fg:06x} on #{bg:06x} has contrast {ratio:.2}"
            );
        };
        for bg in [STAGE, SUNK, BG, PANEL] {
            for fg in [FG, MUTED, WARN, LIVE_TEXT] {
                check(fg, bg, 4.5);
            }
            for indicator in [FOCUS, CONTROL_LINE] {
                check(indicator, bg, 3.);
            }
        }
        for bg in [DISCORD, DISCORD_HOVER, DISCORD_PRESSED] {
            check(0xffffff, bg, 4.5);
            check(FOCUS, bg, 3.);
        }
    }

    #[test]
    fn button_variants_register_hover_and_active_styles_once() {
        // GPUI panics during construction if a composed button sets hover twice.
        // This regression must be caught before the native application is opened.
        let _ = button("primary", "Entrar", true);
        let _ = button("secondary", "Cancelar", false);
        let _ = button_with_icon("icon", "Copiar", "icons/copy.svg", false);
        let _ = quiet_button("quiet", "Sair");
        let _ = discord_button("Entrar com o Discord");
    }
}
