use crate::{
    audio, camera,
    capture::{Capture, Source},
    stream_selection::WatchPlan,
};
use anyhow::{Context, anyhow};
use futures_util::StreamExt;
use livekit::webrtc::video_frame::native::VideoFrameBufferExt;
use livekit::{
    prelude::*,
    webrtc::{
        prelude::VideoFormatType,
        video_source::{RtcVideoSource, native::NativeVideoSource},
        video_stream::native::NativeVideoStream,
    },
};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use telinha_shared::{Quality, RoomCode, SessionCredentials};
use tokio::sync::{mpsc, watch};

#[cfg(test)]
mod switch_test;
pub(crate) mod video;

#[cfg(target_os = "windows")]
use livekit::options::TrackPublishOptions;

pub struct Pixels {
    pub track: String,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}
#[derive(Clone)]
pub struct RemoteStream {
    pub id: String,
    pub title: String,
    pub participant: String,
    pub avatar_url: Option<String>,
    pub kind: VideoKind,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VideoKind {
    Screen,
    Camera,
}
pub enum Event {
    Connected(Option<crate::feedback::Receipt>),
    Disconnected,
    Error(String),
    Notice(String),
    Reconnecting(bool),
    Participants {
        people: Vec<crate::participants::Person>,
        connections: usize,
    },
    Sources {
        request: u64,
        result: Result<Vec<Source>, String>,
        audio_sources: Vec<audio::Application>,
    },
    SourcePreview {
        request: u64,
        index: usize,
        image: Option<image::RgbaImage>,
    },
    StreamAdded(RemoteStream),
    StreamPaused(String),
    StreamRemoved(String),
    ScreenStarted(String),
    Publishing(Option<(String, Quality)>),
    QualityChanged(Result<Quality, String>),
    ScreenLimited,
    CaptureFps(u64),
    QualityStatus(crate::adaptive::Status),
    Cameras {
        request: u64,
        result: Result<Vec<camera::Device>, String>,
    },
    CameraPublishing {
        request: u64,
        stream: Option<(String, String)>,
    },
    CameraError {
        request: u64,
        message: String,
    },
}
pub struct Envelope {
    pub generation: u64,
    pub event: Event,
}
#[derive(Clone)]
struct Events {
    generation: u64,
    sender: async_channel::Sender<Envelope>,
}
impl Events {
    fn send(&self, event: Event) {
        let _ = self.sender.try_send(Envelope {
            generation: self.generation,
            event,
        });
    }
}

pub enum Command {
    Connect {
        generation: u64,
        code: RoomCode,
        guest_name: Option<String>,
    },
    Leave,
    Sources {
        generation: u64,
        request: u64,
    },
    StopSourcePreviews,
    Share {
        source: Source,
        quality: Quality,
        audio: Option<audio::Source>,
    },
    SetQuality(Quality),
    StopSharing,
    CancelShare,
    Cameras {
        generation: u64,
        request: u64,
    },
    StartCamera {
        request: u64,
        device: camera::Device,
    },
    StopCamera {
        request: u64,
    },
}
enum SessionCommand {
    Share {
        source: Source,
        quality: Quality,
        audio: Option<audio::Source>,
    },
    SetQuality(Quality),
    Stop,
    CancelShare,
    StartCamera {
        request: u64,
        device: camera::Device,
    },
    StopCamera {
        request: u64,
    },
}

#[derive(Clone, Default)]
pub struct MediaState {
    pub watching: watch::Sender<WatchPlan>,
    pub preview: crate::local_preview::State,
    pub latest: Arc<Mutex<Option<Pixels>>>,
    pub selected_track: Arc<Mutex<Option<String>>>,
    pub selected_participant: Arc<Mutex<Option<String>>>,
    pub cameras: Arc<Mutex<HashMap<String, Pixels>>>,
    pub focused_camera: Arc<Mutex<Option<String>>>,
    pub gallery: Arc<AtomicBool>,
    pub screens: Arc<Mutex<HashMap<String, Pixels>>>,
}
pub struct Backend {
    pub updates: crate::updates::Status,
    pub commands: mpsc::UnboundedSender<Command>,
    pub events: async_channel::Receiver<Envelope>,
    pub media: MediaState,
    pub volume: Arc<AtomicU32>,
    pub account: crate::account::Account,
    pub feedback: crate::feedback::Client,
}

impl Backend {
    pub fn start(server_url: String) -> Self {
        let updates = crate::updates::Status::default();
        let update_status = updates.clone();
        let (account, account_worker) = crate::account::channel(&server_url);
        let account_token = account.token.clone();
        let (feedback, feedback_worker) = crate::feedback::channel(&server_url);
        let (commands, mut receiver) = mpsc::unbounded_channel();
        let (sender, events) = async_channel::unbounded();
        let media = MediaState::default();
        let worker_media = media.clone();
        let volume = Arc::new(AtomicU32::new(0.75f32.to_bits()));
        let worker_volume = volume.clone();
        std::thread::Builder::new()
            .name("telinha-network".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("runtime Tokio");
                runtime.block_on(async move {
                    let update_task = tokio::spawn(crate::updates::run(update_status));
                    let account_task = tokio::spawn(account_worker.run());
                    let feedback_task = tokio::spawn(feedback_worker.run());
                    let mut current: Option<(
                        watch::Sender<bool>,
                        mpsc::UnboundedSender<SessionCommand>,
                    )> = None;
                    let mut tasks = tokio::task::JoinSet::new();
                    let mut source_task: Option<tokio::task::AbortHandle> = None;
                    while let Some(command) = receiver.recv().await {
                        // Reap completed tasks so repeated sessions do not retain resources.
                        while tasks.try_join_next().is_some() {}
                        match command {
                            Command::Connect {
                                generation,
                                code,
                                guest_name,
                            } => {
                                worker_media.watching.send_replace(WatchPlan::default());
                                *worker_media.focused_camera.lock() = None;
                                worker_media.gallery.store(false, Ordering::Relaxed);
                                worker_media.screens.lock().clear();
                                if let Some(task) = source_task.take() {
                                    task.abort();
                                }
                                if let Some((stop, _)) = current.take() {
                                    let _ = stop.send(true);
                                }
                                let (stop, shutdown) = watch::channel(false);
                                let (tx, rx) = mpsc::unbounded_channel();
                                current = Some((stop, tx));
                                tasks.spawn(session(
                                    SessionRequest {
                                        server: server_url.clone(),
                                        code,
                                        account_token: account_token.lock().clone(),
                                        guest_name,
                                    },
                                    shutdown,
                                    rx,
                                    Events {
                                        generation,
                                        sender: sender.clone(),
                                    },
                                    worker_media.clone(),
                                    worker_volume.clone(),
                                ));
                            }
                            Command::Leave => {
                                worker_media.watching.send_replace(WatchPlan::default());
                                *worker_media.focused_camera.lock() = None;
                                worker_media.gallery.store(false, Ordering::Relaxed);
                                worker_media.screens.lock().clear();
                                if let Some(task) = source_task.take() {
                                    task.abort();
                                }
                                if let Some((stop, _)) = current.take() {
                                    let _ = stop.send(true);
                                }
                            }
                            Command::Sources {
                                generation,
                                request,
                            } => {
                                if let Some(task) = source_task.take() {
                                    task.abort();
                                }
                                let events = Events {
                                    generation,
                                    sender: sender.clone(),
                                };
                                source_task = Some(tasks.spawn(async move {
                                    let result = tokio::task::spawn_blocking(|| {
                                        let sources = crate::capture::sources()?;
                                        let audio_sources = audio::applications(&sources);
                                        Ok::<_, anyhow::Error>((sources, audio_sources))
                                    })
                                    .await
                                    .unwrap_or_else(|_| Err(anyhow!(tr!(session.list_failed))))
                                    .map_err(|e| e.to_string());
                                    let (result, audio_sources) = match result {
                                        Ok((sources, audio_sources)) => {
                                            (Ok(sources), audio_sources)
                                        }
                                        Err(error) => (Err(error), Vec::new()),
                                    };
                                    let sources = result.as_ref().cloned().unwrap_or_default();
                                    events.send(Event::Sources {
                                        request,
                                        result,
                                        audio_sources,
                                    });
                                    let mut previews =
                                        futures_util::stream::iter(sources.into_iter().enumerate())
                                            .map(|(index, source)| async move {
                                                // X11 lists source IDs, but the snapshot
                                                // worker is only implemented on Windows.
                                                let image = if cfg!(target_os = "windows")
                                                    && index < crate::source_preview::MAX_PREVIEWS
                                                    && source.id.is_some()
                                                {
                                                    crate::source_preview::snapshot(source)
                                                        .await
                                                        .ok()
                                                } else {
                                                    None
                                                };
                                                (index, image)
                                            })
                                            .buffer_unordered(2);
                                    while let Some((index, image)) = previews.next().await {
                                        events.send(Event::SourcePreview {
                                            request,
                                            index,
                                            image,
                                        });
                                    }
                                }));
                            }
                            Command::StopSourcePreviews => {
                                if let Some(task) = source_task.take() {
                                    task.abort();
                                }
                            }
                            Command::Share {
                                source,
                                quality,
                                audio,
                            } => {
                                if let Some((_, tx)) = &current {
                                    let _ = tx.send(SessionCommand::Share {
                                        source,
                                        quality,
                                        audio,
                                    });
                                }
                            }
                            Command::SetQuality(quality) => {
                                if let Some((_, tx)) = &current {
                                    let _ = tx.send(SessionCommand::SetQuality(quality));
                                }
                            }
                            Command::StopSharing => {
                                if let Some((_, tx)) = &current {
                                    let _ = tx.send(SessionCommand::Stop);
                                }
                            }
                            Command::CancelShare => {
                                if let Some((_, tx)) = &current {
                                    let _ = tx.send(SessionCommand::CancelShare);
                                }
                            }
                            Command::Cameras {
                                generation,
                                request,
                            } => {
                                let events = Events {
                                    generation,
                                    sender: sender.clone(),
                                };
                                tasks.spawn(async move {
                                    let result = camera::devices().await.map_err(|e| e.to_string());
                                    events.send(Event::Cameras { request, result });
                                });
                            }
                            Command::StartCamera { request, device } => {
                                if let Some((_, tx)) = &current {
                                    let _ =
                                        tx.send(SessionCommand::StartCamera { request, device });
                                }
                            }
                            Command::StopCamera { request } => {
                                if let Some((_, tx)) = &current {
                                    let _ = tx.send(SessionCommand::StopCamera { request });
                                }
                            }
                        }
                    }
                    if let Some((stop, _)) = current {
                        let _ = stop.send(true);
                    }
                    if let Some(task) = source_task {
                        task.abort();
                    }
                    let _ = tokio::time::timeout(Duration::from_secs(3), async {
                        while tasks.join_next().await.is_some() {}
                    })
                    .await;
                    feedback_task.abort();
                    account_task.abort();
                    update_task.abort();
                });
            })
            .expect("thread de rede");
        Self {
            updates,
            commands,
            events,
            media,
            volume,
            account,
            feedback,
        }
    }
}

/// The only resolver: Discord can later provide the same room credentials.
pub async fn resolve(
    server_url: &str,
    code: &RoomCode,
    guest_name: &str,
) -> anyhow::Result<(SessionCredentials, crate::encryption::Session)> {
    let identity = telinha_shared::e2ee::Identity::new();
    let mut credentials = resolve_with_account(
        server_url,
        code,
        None,
        Some(guest_name),
        &identity.public_key(),
    )
    .await?;
    let encryption = crate::encryption::Session::new(server_url, &mut credentials, identity)?;
    Ok((credentials, encryption))
}

async fn resolve_with_account(
    server_url: &str,
    code: &RoomCode,
    account_token: Option<&str>,
    guest_name: Option<&str>,
    public_key: &str,
) -> anyhow::Result<SessionCredentials> {
    let url = reqwest::Url::parse(server_url).context(tr!(session.invalid_server))?;
    anyhow::ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))),
        tr!(session.insecure_server)
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()?;
    let mut request = client
        .get(format!("{}/token", server_url.trim_end_matches('/')))
        .query(&[
            ("room", code.as_str()),
            ("e2ee_version", "1"),
            ("e2ee_key", public_key),
        ]);
    if let Some(token) = account_token {
        request = request.bearer_auth(token);
    } else {
        let name = crate::locale::guest_name(guest_name.unwrap_or_default())
            .map_err(|message| anyhow!(message))?;
        request = request.query(&[("guest_name", name)]);
    }
    let response = request
        .send()
        .await
        .map_err(|_| anyhow!(tr!(session.offline)))?;
    if !response.status().is_success() {
        #[derive(serde::Deserialize)]
        struct ErrorResponse {
            message: String,
        }
        let message = response
            .json::<ErrorResponse>()
            .await
            .map(|e| e.message)
            .unwrap_or_else(|_| tr!(session.open_failed).into());
        return Err(anyhow!(message));
    }
    let credentials = response
        .json::<SessionCredentials>()
        .await
        .context(tr!(session.invalid_response))?;
    anyhow::ensure!(
        credentials.room == code.as_str(),
        tr!(session.room_mismatch)
    );
    Ok(credentials)
}

struct SessionRequest {
    server: String,
    code: RoomCode,
    account_token: Option<String>,
    guest_name: Option<String>,
}

fn connection_count(room: &Room) -> usize {
    // A full room update and individual join/leave events can arrive apart.
    (room.num_participants() as usize).max(room.remote_participants().len() + 1)
}

fn participants_event(room: &Room) -> Event {
    let people = crate::participants::roster(
        std::iter::once(Participant::Local(room.local_participant()))
            .chain(
                room.remote_participants()
                    .into_values()
                    .map(Participant::Remote),
            )
            .map(|peer| {
                let tracks = peer.track_publications();
                crate::participants::Peer {
                    identity: peer.identity().to_string(),
                    name: peer.name(),
                    metadata: peer.metadata(),
                    local: matches!(peer, Participant::Local(_)),
                    screen: tracks.values().any(|track| {
                        track.source() == TrackSource::Screenshare && !track.is_muted()
                    }),
                    camera: tracks
                        .values()
                        .any(|track| track.source() == TrackSource::Camera && !track.is_muted()),
                }
            }),
    );
    Event::Participants {
        people,
        connections: connection_count(room),
    }
}

async fn session(
    request: SessionRequest,
    mut shutdown: watch::Receiver<bool>,
    commands: mpsc::UnboundedReceiver<SessionCommand>,
    events: Events,
    media: MediaState,
    volume: Arc<AtomicU32>,
) {
    let connect = async {
        let identity = telinha_shared::e2ee::Identity::new();
        let mut credentials = resolve_with_account(
            &request.server,
            &request.code,
            request.account_token.as_deref(),
            request.guest_name.as_deref(),
            &identity.public_key(),
        )
        .await?;
        let encryption =
            crate::encryption::Session::new(&request.server, &mut credentials, identity)?;
        let mut options = encryption.options();
        options.auto_subscribe = false;
        let connection = tokio::time::timeout(
            Duration::from_secs(20),
            Room::connect(&credentials.url, &credentials.token, options),
        )
        .await
        .context(tr!(session.timeout))?
        .map_err(|_| anyhow!(tr!(session.join_failed)))?;
        let receipt = credentials
            .feedback_token
            .map(|token| crate::feedback::Receipt {
                token,
                connected_at: Instant::now(),
            });
        Ok::<_, anyhow::Error>((connection, receipt, encryption))
    };
    let result = tokio::select! { _ = shutdown.changed() => return, result = connect => result };
    let ((room, room_events), receipt, mut encryption) = match result {
        Ok(connection) => connection,
        Err(error) => {
            events.send(Event::Error(error.to_string()));
            events.send(Event::Disconnected);
            return;
        }
    };
    events.send(Event::Connected(receipt));
    events.send(participants_event(&room));
    tokio::select! {
        _ = shutdown.changed() => {},
        result = encryption.run() => {
            if result.is_err() {
                events.send(Event::Error(tr!(session.keys_interrupted).into()));
            }
        },
        _ = connected(&room, commands, room_events, events.clone(), media, volume) => {},
    }
    encryption.leave().await;
    let _ = tokio::time::timeout(Duration::from_secs(3), room.close()).await;
    events.send(Event::Disconnected);
}

struct RemoteTasks(HashMap<String, tokio::task::JoinHandle<()>>);
impl Drop for RemoteTasks {
    fn drop(&mut self) {
        for task in self.0.values() {
            task.abort();
        }
    }
}
struct Sharing {
    capture: Capture,
    track: LocalVideoTrack,
    _adaptive: crate::adaptive::Worker,
    _preview: crate::local_preview::Worker,
    #[cfg(target_os = "windows")]
    _audio: Option<audio::windows::ProcessAudio>,
    #[cfg(target_os = "windows")]
    audio_application: Option<audio::Source>,
}

impl Sharing {
    /// Change the encoder limits without reopening the desktop capturer or
    /// touching its fault channel, the audio source or the webcam.
    async fn change_quality(
        &mut self,
        room: &Room,
        quality: Quality,
        preview: &crate::local_preview::State,
    ) -> anyhow::Result<()> {
        // The roster can change between opening the menu and clicking.
        anyhow::ensure!(
            quality.for_room(connection_count(room)) == quality,
            tr!(session.quality_room, max = Quality::MAX_QUAD_HD_CONNECTIONS)
        );
        if quality == self.capture.control.ceiling() {
            return Ok(());
        }
        let source = self.capture.source_for(quality);
        let track = publish_screen_video(room, &source, quality, &self.track.name())
            .await
            .context(tr!(session.quality_failed))?;
        // Only redirect the callback after LiveKit accepts the new sender.
        self.capture.set_quality(quality, source);
        self.install_track(room, track, preview).await;
        self._adaptive =
            crate::adaptive::Worker::start(self.track.clone(), self.capture.control.clone());
        Ok(())
    }

    async fn install_track(
        &mut self,
        room: &Room,
        track: LocalVideoTrack,
        preview: &crate::local_preview::State,
    ) {
        let previous = std::mem::replace(&mut self.track, track);
        previous.disable();
        let _ = room
            .local_participant()
            .unpublish_track(&previous.sid())
            .await;
        self._preview = crate::local_preview::Worker::start(self.track.clone(), preview.clone());
    }

    async fn replace_screen(
        &mut self,
        room: &Room,
        mut next: Capture,
        name: &str,
        preview: &crate::local_preview::State,
    ) -> anyhow::Result<()> {
        let previous = self.capture.source.video_resolution();
        let size = next.source.video_resolution();
        let same_quality = self.capture.control.ceiling() == next.control.ceiling();
        // The source's initial dimensions also set the thumbnail scale. A
        // small window can have no thumbnail at all, even at the same ceiling.
        if same_quality && (previous.width, previous.height) == (size.width, size.height) {
            next.replace(&self.capture);
        } else {
            next.control.preserve_profile(&self.capture.control);
            // LiveKit 0.10.1 sets the sender limits at publish time. Prepare
            // a new video publication before retiring the previous one, so a
            // rejected switch leaves the old screen, audio and camera intact.
            let track = publish_screen(room, &next, name).await?;
            self.install_track(room, track, preview).await;
        }
        self.capture = next;
        self._adaptive =
            crate::adaptive::Worker::start(self.track.clone(), self.capture.control.clone());
        Ok(())
    }
}

async fn enforce_room_limit(
    room: &Room,
    sharing: &mut Option<Sharing>,
    events: &Events,
    preview: &crate::local_preview::State,
) {
    let Some(current) = sharing else { return };
    let quality = current.capture.control.ceiling();
    if quality != Quality::QuadHd30 || quality.for_room(connection_count(room)) == quality {
        return;
    }

    // Stop the expensive sender before negotiating the smaller one. If that
    // fails, stop screen sharing rather than silently exceeding the room cap.
    current.track.disable();
    current.capture.limit_to_full_hd();
    match publish_screen(room, &current.capture, &current.track.name()).await {
        Ok(track) => {
            current.install_track(room, track, preview).await;
            current._adaptive = crate::adaptive::Worker::start(
                current.track.clone(),
                current.capture.control.clone(),
            );
            events.send(Event::ScreenLimited);
        }
        Err(error) => {
            unpublish(room, sharing, events).await;
            events.send(Event::Error(error.to_string()));
        }
    }
}

async fn unpublish(room: &Room, sharing: &mut Option<Sharing>, events: &Events) {
    sharing.take(); // Stop capture immediately, even if signalling is unavailable.
    unpublish_kind(room, VideoKind::Screen).await;
    events.send(Event::Publishing(None));
}

pub(crate) async fn unpublish_kind(room: &Room, kind: VideoKind) {
    for (_, publication) in room.local_participant().track_publications() {
        let owned = match kind {
            VideoKind::Screen => matches!(
                publication.source(),
                TrackSource::Screenshare | TrackSource::ScreenshareAudio
            ),
            VideoKind::Camera => publication.source() == TrackSource::Camera,
        };
        if !owned {
            continue;
        }
        let _ = tokio::time::timeout(
            Duration::from_secs(4),
            room.local_participant().unpublish_track(&publication.sid()),
        )
        .await;
    }
}

struct Webcam {
    id: String,
    capture: camera::Capture,
}

fn announce(
    publication: &RemoteTrackPublication,
    participant: &RemoteParticipant,
    events: &Events,
) {
    if publication.kind() != TrackKind::Video {
        return;
    }
    let kind = if publication.source() == TrackSource::Camera {
        VideoKind::Camera
    } else {
        VideoKind::Screen
    };
    let name = participant.name();
    let title = if name.is_empty() {
        publication.name()
    } else if kind == VideoKind::Camera {
        name
    } else {
        format!("{name} · {}", publication.name())
    };
    let avatar_url = serde_json::from_str::<telinha_shared::UserProfile>(&participant.metadata())
        .ok()
        .map(|user| user.avatar_url)
        .filter(|url| crate::account::avatar_url_is_valid(url));
    events.send(Event::StreamAdded(RemoteStream {
        id: publication.sid().to_string(),
        title,
        participant: participant.identity().to_string(),
        avatar_url,
        kind,
    }));
}

fn apply_video_quality(publication: &RemoteTrackPublication, plan: &WatchPlan) {
    if publication.kind() == TrackKind::Video
        && publication.simulcasted()
        && publication.is_subscribed()
        && let Some(quality) = plan.video_quality(publication.sid().as_str())
    {
        publication.set_video_quality(quality);
    }
}

pub(crate) fn apply_subscriptions(room: &Room, plan: &WatchPlan) {
    let mut start = Vec::new();
    for peer in room.remote_participants().into_values() {
        let publications = peer.track_publications();
        let audio = if plan.audio_owner.as_deref() == Some(peer.identity().as_str()) {
            publications
                .values()
                .filter(|p| p.source() == TrackSource::ScreenshareAudio)
                .map(|p| p.sid())
                .min()
        } else {
            None
        };
        for (sid, publication) in publications {
            let wanted = match publication.kind() {
                TrackKind::Video => plan.contains(sid.as_str()),
                TrackKind::Audio => audio.as_ref() == Some(&sid),
            };
            if wanted != publication.is_desired() {
                if wanted {
                    start.push(publication);
                } else {
                    publication.set_subscribed(false);
                }
            } else if wanted {
                apply_video_quality(&publication, plan);
            }
        }
    }
    for publication in start {
        publication.set_subscribed(true);
    }
}

async fn connected(
    room: &Room,
    mut commands: mpsc::UnboundedReceiver<SessionCommand>,
    mut room_events: mpsc::UnboundedReceiver<RoomEvent>,
    events: Events,
    media: MediaState,
    volume: Arc<AtomicU32>,
) {
    let mut tasks = RemoteTasks(HashMap::new());
    let mut watching = media.watching.subscribe();
    let mut sharing: Option<Sharing> = None;
    let mut share_request = 0u64;
    let mut preparing_screen = tokio::task::JoinSet::new();
    let (_, mut capture_faults) = mpsc::unbounded_channel();
    let (_, mut audio_errors) = mpsc::unbounded_channel::<String>();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut previous_frames = 0;
    let mut webcam: Option<Webcam> = None;
    let mut camera_request = 0;
    let mut preparing_camera = tokio::task::JoinSet::new();
    let (camera_faults, mut camera_errors) = mpsc::unbounded_channel();
    let mut camera_tick = tokio::time::interval(Duration::from_millis(33));
    loop {
        tokio::select! {
            Ok(()) = watching.changed() => apply_subscriptions(room, &watching.borrow_and_update()),
            command = commands.recv() => match command {
                Some(SessionCommand::Stop) => {
                    share_request = share_request.wrapping_add(1);
                    preparing_screen.abort_all();
                    unpublish(room, &mut sharing, &events).await;
                },
                Some(SessionCommand::CancelShare) => {
                    share_request = share_request.wrapping_add(1);
                    preparing_screen.abort_all();
                },
                Some(SessionCommand::SetQuality(quality)) => {
                    if let Some(current) = &mut sharing {
                        let result = current.change_quality(room, quality, &media.preview).await;
                        events.send(Event::QualityChanged(result.map(|()| quality).map_err(|e| e.to_string())));
                        // Someone may have joined during negotiation.
                        enforce_room_limit(room, &mut sharing, &events, &media.preview).await;
                    }
                }
                Some(SessionCommand::Share { source, quality, audio }) => {
                    share_request = share_request.wrapping_add(1);
                    let request = share_request;
                    preparing_screen.abort_all();
                    let (faults, receiver) = mpsc::unbounded_channel();
                    preparing_screen.spawn(async move {
                        let capture = Capture::start(source.clone(), quality, faults).await;
                        (request, source, audio, capture, receiver)
                    });
                }
                Some(SessionCommand::StartCamera { request, device }) => {
                    camera_request = request;
                    preparing_camera.abort_all();
                    webcam.take();
                    unpublish_kind(room, VideoKind::Camera).await;
                    let faults = camera_faults.clone();
                    preparing_camera.spawn(async move {
                        let result = camera::Capture::start(device.clone(), request, faults).await;
                        (request, device, result)
                    });
                }
                Some(SessionCommand::StopCamera { request }) => {
                    camera_request = request;
                    preparing_camera.abort_all();
                    webcam.take();
                    unpublish_kind(room, VideoKind::Camera).await;
                    events.send(Event::CameraPublishing { request, stream: None });
                }
                None => break,
            },
            Some(result) = preparing_screen.join_next(), if !preparing_screen.is_empty() => {
                if let Ok((request, source, audio, capture, receiver)) = result && request == share_request {
                    match capture {
                        Ok(mut capture) => {
                            // The room can grow while a system picker is open.
                            let requested = capture.control.ceiling();
                            let limited = requested.for_room(connection_count(room)) != requested;
                            if limited {
                                capture.limit_to_full_hd();
                            }
                            let quality = capture.control.ceiling();
                            if let Some(current) = &mut sharing {
                                if let Err(error) = current.replace_screen(room, capture, &source.name, &media.preview).await {
                                    events.send(Event::Error(error.to_string()));
                                    continue;
                                }
                                #[cfg(target_os = "windows")]
                                if current.audio_application != audio || (audio.is_some() && current._audio.is_none()) {
                                    current._audio.take();
                                    unpublish_audio(room).await;
                                    let (faults, receiver) = mpsc::unbounded_channel();
                                    audio_errors = receiver;
                                    current._audio = publish_audio(room, audio.clone(), faults, &events).await;
                                    current.audio_application = audio;
                                }
                            } else {
                                let (audio_faults, audio_receiver) = mpsc::unbounded_channel();
                                match publish(room, capture, &source.name, audio, PublishContext { audio_faults, events: &events, preview: &media.preview }).await {
                                    Ok(value) => {
                                        sharing = Some(value);
                                        audio_errors = audio_receiver;
                                    }
                                    Err(error) => {
                                        unpublish(room, &mut sharing, &events).await;
                                        events.send(Event::Error(error.to_string()));
                                        continue;
                                    }
                                }
                            }
                            capture_faults = receiver;
                            previous_frames = 0;
                            events.send(Event::Publishing(Some((source.name, quality))));
                            if limited {
                                events.send(Event::ScreenLimited);
                            }
                            enforce_room_limit(room, &mut sharing, &events, &media.preview).await;
                        }
                        Err(error) => events.send(Event::Error(error.to_string())),
                    }
                }
            },
            Some(result) = preparing_camera.join_next(), if !preparing_camera.is_empty() => {
                if let Ok((request, device, result)) = result && request == camera_request {
                    match result {
                        Ok(capture) => {
                            match publish_camera(room, &capture).await {
                                Ok(()) => {
                                    let id = format!("local-camera-{}-{request}", events.generation);
                                    events.send(Event::CameraPublishing { request, stream: Some((id.clone(), device.name)) });
                                    webcam = Some(Webcam { id, capture });
                                }
                                Err(error) => {
                                    drop(capture);
                                    unpublish_kind(room, VideoKind::Camera).await;
                                    events.send(Event::CameraError { request, message: error.to_string() });
                                }
                            }
                        }
                        Err(error) => events.send(Event::CameraError { request, message: error.to_string() }),
                    }
                }
            },
            Some((request, message)) = camera_errors.recv() => if request == camera_request {
                preparing_camera.abort_all();
                webcam.take();
                unpublish_kind(room, VideoKind::Camera).await;
                events.send(Event::CameraError { request, message });
            },
            _ = camera_tick.tick(), if webcam.is_some() => {
                if let Some(webcam) = &webcam {
                    webcam.capture.preview_focused.store(
                        !media.gallery.load(Ordering::Relaxed) && media.focused_camera.lock().as_deref() == Some(&webcam.id), Ordering::Relaxed,
                    );
                }
                if let Some(webcam) = &webcam && let Some(frame) = webcam.capture.preview.lock().take() {
                    media.cameras.lock().insert(webcam.id.clone(), Pixels { track: webcam.id.clone(), width: frame.width, height: frame.height, bgra: frame.bgra });
                }
            },
            fault = capture_faults.recv(), if sharing.is_some() => {
                unpublish(room, &mut sharing, &events).await;
                events.send(Event::Error(fault.unwrap_or_else(|| tr!(session.capture_ended).into())));
            },
            Some(fault) = audio_errors.recv(), if sharing.is_some() => {
                #[cfg(target_os = "windows")]
                if let Some(sharing) = &mut sharing { sharing._audio.take(); }
                for (_, publication) in room.local_participant().track_publications() {
                    if publication.source() == TrackSource::ScreenshareAudio {
                        let _ = tokio::time::timeout(Duration::from_secs(4), room.local_participant().unpublish_track(&publication.sid())).await;
                    }
                }
                events.send(Event::Notice(tr!(session.audio_stopped, fault = fault)));
            },
            _ = tick.tick() => if let Some(sharing) = &sharing {
                let frames = sharing.capture.frames.load(Ordering::Relaxed);
                events.send(Event::CaptureFps(frames.saturating_sub(previous_frames))); previous_frames = frames;
                events.send(Event::QualityStatus(sharing.capture.control.status()));
            },
            event = room_events.recv() => {
                if matches!(&event,
                    Some(RoomEvent::ParticipantConnected(_) | RoomEvent::RoomUpdated { .. } | RoomEvent::Reconnected)
                ) {
                    enforce_room_limit(room, &mut sharing, &events, &media.preview).await;
                }
                match event {
                    Some(RoomEvent::Connected { participants_with_tracks }) => {
                        for (peer, publications) in participants_with_tracks {
                            for publication in publications { announce(&publication, &peer, &events); }
                        }
                        apply_subscriptions(room, &watching.borrow());
                    }
                    Some(RoomEvent::TrackPublished { publication, participant }) => {
                        // Initial discovery and resubscription must stay silent.
                        if publication.source() == TrackSource::Screenshare {
                            events.send(Event::ScreenStarted(participant.identity().to_string()));
                        }
                        announce(&publication, &participant, &events);
                        apply_subscriptions(room, &watching.borrow());
                        events.send(participants_event(room));
                    }
                    Some(RoomEvent::TrackSubscribed { track, publication, participant }) => {
                        if !publication.is_desired() || !publication.is_subscribed() { continue; }
                        if publication.encryption_type() != livekit::e2ee::EncryptionType::Gcm {
                            events.send(Event::Error(tr!(session.insecure_track).into()));
                            break;
                        }
                        // The SFU may ignore settings sent before subscription.
                        apply_video_quality(&publication, &watching.borrow());
                        let sid = publication.sid().to_string();
                        if let Some(previous) = tasks.0.remove(&sid) { previous.abort(); }
                        match track {
                            RemoteTrack::Video(track) => {
                                let kind = if publication.source() == TrackSource::Camera { VideoKind::Camera } else { VideoKind::Screen };
                                let media = media.clone(); let stream_id = sid.clone();
                                tasks.0.insert(sid, tokio::spawn(async move {
                                    let mut stream = NativeVideoStream::new(track.rtc_track());
                                    let mut last_preview = Instant::now() - Duration::from_secs(1);
                                    while let Some(frame) = stream.next().await {
                                        if !media.watching.borrow().contains(&stream_id) { continue; }
                                        let focus = media.focused_camera.lock().clone();
                                        let gallery = media.gallery.load(Ordering::Relaxed);
                                        if kind == VideoKind::Screen && !gallery && (focus.is_some() || media.selected_track.lock().as_deref() != Some(&stream_id)) { continue; }
                                        let (preview_width, preview_height, interval) = if kind == VideoKind::Camera {
                                            camera::view_profile(frame.buffer.width(), frame.buffer.height(), !gallery && focus.as_deref() == Some(&stream_id))
                                        } else {
                                            let (max_w, max_h, fps) = video::SCREEN_PREVIEW;
                                            let (width, height) = camera::fit(frame.buffer.width(), frame.buffer.height(), max_w, max_h);
                                            (width, height, Duration::from_millis(1000 / u64::from(fps)))
                                        };
                                        if (kind == VideoKind::Camera || gallery) && last_preview.elapsed() < interval { continue; }
                                        let mut buffer = frame.buffer.to_i420();
                                        let (width,height) = if kind == VideoKind::Camera || gallery { (preview_width, preview_height) } else { Quality::QuadHd30.fit(frame.buffer.width(),frame.buffer.height()) };
                                        if (width,height) != (frame.buffer.width(), frame.buffer.height()) { buffer = buffer.scale(width as i32,height as i32); }
                                        let mut bgra = vec![0; width as usize * height as usize * 4];
                                        buffer.to_argb(VideoFormatType::ARGB, &mut bgra, width * 4, width as i32, height as i32);
                                        let pixels = Pixels { track: stream_id.clone(), width, height, bgra };
                                        if kind == VideoKind::Camera {
                                            last_preview = Instant::now();
                                            media.cameras.lock().insert(stream_id.clone(), pixels);
                                        } else if gallery {
                                            last_preview = Instant::now();
                                            if media.gallery.load(Ordering::Relaxed) {
                                                media.screens.lock().insert(stream_id.clone(), pixels);
                                            }
                                        } else {
                                            // Selection may have changed while converting this frame.
                                            let selected = media.selected_track.lock();
                                            if selected.as_deref() == Some(&stream_id) {
                                                *media.latest.lock() = Some(pixels);
                                            }
                                        }
                                    }
                                }));
                            }
                            RemoteTrack::Audio(track) => {
                                let events = events.clone(); let volume = volume.clone();
                                let selected = media.selected_participant.clone(); let participant = participant.identity().to_string();
                                tasks.0.insert(sid, tokio::spawn(async move {
                                    if let Err(error) = audio::play(track, volume, selected, participant).await { events.send(Event::Notice(error.to_string())); }
                                }));
                            }
                        }
                    }
                    Some(RoomEvent::TrackUnsubscribed { publication, .. }) => {
                        if publication.is_subscribed() { continue; }
                        let sid = publication.sid().to_string();
                        if let Some(task) = tasks.0.remove(&sid) { task.abort(); }
                        media.cameras.lock().remove(&sid);
                        media.screens.lock().remove(&sid);
                        let mut latest = media.latest.lock();
                        if latest.as_ref().is_some_and(|frame| frame.track == sid) { latest.take(); }
                        drop(latest);
                        // The publication still exists. Reconnects and subscription
                        // changes must not make the UI choose another publisher.
                        events.send(Event::StreamPaused(sid));
                    }
                    Some(RoomEvent::TrackUnpublished { publication, .. }) => {
                        let sid = publication.sid().to_string();
                        if let Some(task) = tasks.0.remove(&sid) { task.abort(); }
                        media.cameras.lock().remove(&sid);
                        media.screens.lock().remove(&sid);
                        let mut latest = media.latest.lock();
                        if latest.as_ref().is_some_and(|frame| frame.track == sid) { latest.take(); }
                        drop(latest);
                        events.send(Event::StreamRemoved(sid));
                        if publication.source() == TrackSource::ScreenshareAudio {
                            apply_subscriptions(room, &watching.borrow());
                        }
                        events.send(participants_event(room));
                    }
                    Some(RoomEvent::ParticipantConnected(_)) | Some(RoomEvent::ParticipantDisconnected(_))
                    | Some(RoomEvent::RoomUpdated { .. })
                    | Some(RoomEvent::ParticipantNameChanged { .. }) | Some(RoomEvent::ParticipantMetadataChanged { .. })
                    | Some(RoomEvent::LocalTrackPublished { .. })
                    | Some(RoomEvent::LocalTrackUnpublished { .. }) | Some(RoomEvent::LocalTrackRepublished { .. })
                    | Some(RoomEvent::TrackMuted { .. }) | Some(RoomEvent::TrackUnmuted { .. }) => events.send(participants_event(room)),
                    Some(RoomEvent::Reconnecting) => events.send(Event::Reconnecting(true)),
                    Some(RoomEvent::Reconnected) => {
                        for peer in room.remote_participants().into_values() {
                            for publication in peer.track_publications().into_values() {
                                announce(&publication, &peer, &events);
                            }
                        }
                        apply_subscriptions(room, &watching.borrow());
                        events.send(participants_event(room));
                        events.send(Event::Reconnecting(false));
                    },
                    Some(RoomEvent::TrackSubscriptionFailed { .. }) => events.send(Event::Notice(tr!(session.subscribe_failed).into())),
                    Some(RoomEvent::Disconnected { .. }) | None => { events.send(Event::Error(tr!(session.disconnected).into())); break; },
                    _ => {},
                }
            }
        }
    }
}

async fn publish_camera(room: &Room, capture: &camera::Capture) -> anyhow::Result<()> {
    let track = LocalVideoTrack::create_video_track(
        tr!(session.webcam),
        RtcVideoSource::Native(capture.source.clone()),
    );
    tokio::time::timeout(
        Duration::from_secs(12),
        room.local_participant().publish_track(
            LocalTrack::Video(track),
            video::camera_options(capture.source.video_resolution()),
        ),
    )
    .await
    .context(tr!(session.camera_timeout))?
    .context(tr!(session.camera_failed))?;
    Ok(())
}

struct PublishContext<'a> {
    audio_faults: mpsc::UnboundedSender<String>,
    events: &'a Events,
    preview: &'a crate::local_preview::State,
}

async fn publish_screen(
    room: &Room,
    capture: &Capture,
    name: &str,
) -> anyhow::Result<LocalVideoTrack> {
    publish_screen_video(room, &capture.source, capture.control.ceiling(), name).await
}

async fn publish_screen_video(
    room: &Room,
    source: &NativeVideoSource,
    quality: Quality,
    name: &str,
) -> anyhow::Result<LocalVideoTrack> {
    let track = LocalVideoTrack::create_video_track(name, RtcVideoSource::Native(source.clone()));
    tokio::time::timeout(
        Duration::from_secs(12),
        room.local_participant().publish_track(
            LocalTrack::Video(track.clone()),
            video::screen_options(quality, source.video_resolution()),
        ),
    )
    .await
    .context(tr!(session.publish_timeout))?
    .context(tr!(session.publish_failed))?;
    Ok(track)
}

async fn publish(
    room: &Room,
    capture: Capture,
    name: &str,
    audio_application: Option<audio::Source>,
    context: PublishContext<'_>,
) -> anyhow::Result<Sharing> {
    let PublishContext {
        audio_faults,
        events,
        preview,
    } = context;
    let track = publish_screen(room, &capture, name).await?;
    #[cfg(target_os = "windows")]
    let audio = publish_audio(room, audio_application.clone(), audio_faults, events).await;
    #[cfg(not(target_os = "windows"))]
    let _ = (audio_application, audio_faults, events);
    let adaptive = crate::adaptive::Worker::start(track.clone(), capture.control.clone());
    Ok(Sharing {
        capture,
        track: track.clone(),
        _adaptive: adaptive,
        _preview: crate::local_preview::Worker::start(track, preview.clone()),
        #[cfg(target_os = "windows")]
        _audio: audio,
        #[cfg(target_os = "windows")]
        audio_application,
    })
}

#[cfg(target_os = "windows")]
async fn unpublish_audio(room: &Room) {
    for (_, publication) in room.local_participant().track_publications() {
        if publication.source() == TrackSource::ScreenshareAudio {
            let _ = tokio::time::timeout(
                Duration::from_secs(4),
                room.local_participant().unpublish_track(&publication.sid()),
            )
            .await;
        }
    }
}

#[cfg(target_os = "windows")]
async fn publish_audio(
    room: &Room,
    audio_application: Option<audio::Source>,
    audio_faults: mpsc::UnboundedSender<String>,
    events: &Events,
) -> Option<audio::windows::ProcessAudio> {
    if let Some(application) = audio_application {
        let name = match &application {
            audio::Source::Desktop => tr!(session.desktop_audio),
            audio::Source::Application(_) => tr!(session.app_audio),
        };
        let result = async {
            let capture = audio::windows::ProcessAudio::start(application, audio_faults).await?;
            let track = livekit::track::LocalAudioTrack::create_audio_track(
                name,
                livekit::webrtc::audio_source::RtcAudioSource::Native(capture.source.clone()),
            );
            tokio::time::timeout(
                Duration::from_secs(12),
                room.local_participant().publish_track(
                    LocalTrack::Audio(track),
                    TrackPublishOptions {
                        source: TrackSource::ScreenshareAudio,
                        ..Default::default()
                    },
                ),
            )
            .await
            .context(tr!(session.audio_timeout))?
            .context(tr!(session.audio_failed))?;
            Ok::<_, anyhow::Error>(capture)
        }
        .await;
        match result {
            Ok(capture) => Some(capture),
            Err(error) => {
                events.send(Event::Notice(tr!(
                    session.audio_requirements,
                    error = error
                )));
                None
            }
        }
    } else {
        None
    }
}
