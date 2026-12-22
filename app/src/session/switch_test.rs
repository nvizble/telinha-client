//! Synthetic screen switches against a local test API and LiveKit SFU.
use super::*;
use crate::capture::tests::synthetic_screen;
use anyhow::{Result, ensure};
use livekit::webrtc::{prelude::VideoResolution, video_source::native::NativeVideoSource};
use tokio::time::{sleep, timeout};

fn local(url: &str) -> Result<()> {
    let url = reqwest::Url::parse(url)?;
    ensure!(matches!(url.host_str(), Some("localhost" | "127.0.0.1")));
    Ok(())
}

async fn guest(
    server: &str,
    code: &RoomCode,
    workers: &mut tokio::task::JoinSet<Result<()>>,
) -> Result<Room> {
    let (credentials, mut encryption) = resolve(server, code, "Synthetic guest").await?;
    local(&credentials.url)?;
    let mut options = encryption.options();
    options.auto_subscribe = false;
    let (room, _) = Room::connect(&credentials.url, &credentials.token, options).await?;
    workers.spawn(async move { encryption.run().await });
    Ok(room)
}

async fn check_screen(
    room: &Room,
    viewer: &Backend,
    quality: Quality,
    size: (u32, u32),
) -> Result<String> {
    let publications = room.local_participant().track_publications();
    assert_eq!(publications.len(), 2);
    let screen = publications
        .values()
        .find(|p| p.source() == TrackSource::Screenshare)
        .context("missing screen")?;
    assert_eq!(screen.encryption_type(), livekit::e2ee::EncryptionType::Gcm);
    let options = screen.publish_options();
    let dimensions = screen.dimension();
    assert_eq!((dimensions.0, dimensions.1), size);
    if matches!(
        options.video_codec,
        livekit::options::VideoCodec::VP8 | livekit::options::VideoCodec::H264
    ) {
        assert_eq!(options.simulcast, size.0 > 640);
    }
    let encoding = options.video_encoding.as_ref().unwrap();
    assert_eq!(encoding.max_framerate, f64::from(quality.fps()));
    let bitrate = match quality {
        Quality::QuadHd30 if options.simulcast => 7_600_000,
        _ => quality.bitrate(),
    };
    assert_eq!(encoding.max_bitrate, bitrate);
    let sid = screen.sid().to_string();
    *viewer.media.selected_track.lock() = Some(sid.clone());
    viewer.media.latest.lock().take();
    viewer
        .media
        .watching
        .send_replace(WatchPlan::with_spotlight(Some(&sid), [], None));
    let began = Instant::now();
    // The SFU can begin on the thumbnail while WebRTC estimates bandwidth.
    // Require a full-size decoded frame even when the sender already reports
    // both layers as active.
    timeout(Duration::from_secs(30), async {
        loop {
            if viewer
                .media
                .latest
                .lock()
                .as_ref()
                .is_some_and(|p| p.track == sid && (p.width, p.height) == size)
            {
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .with_context(|| {
        let actual = viewer
            .media
            .latest
            .lock()
            .as_ref()
            .map(|p| (p.width, p.height));
        let layers = match screen.track() {
            Some(LocalTrack::Video(track)) => track.publishing_layers(),
            _ => Vec::new(),
        };
        format!("Expected {size:?} at {quality:?}, received {actual:?}, layers {layers:?}")
    })?;
    println!(
        "Verified encrypted {size:?} with {} and a {bitrate} bit/s sender limit after {:?}",
        quality.label(),
        began.elapsed()
    );
    Ok(sid)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a loopback Telinha test API and LiveKit server"]
async fn switching_quality_and_fifth_connection_update_the_live_publication() -> Result<()> {
    let server = std::env::var("TELINHA_SERVER_URL")?;
    local(&server)?;
    let code = RoomCode::generate();
    let mut workers = tokio::task::JoinSet::new();
    let room = guest(&server, &code, &mut workers).await?;
    let viewer = Backend::start(server.clone());
    let viewer_events = viewer.events.clone();
    let first_stop = tokio::spawn(async move {
        let mut screens = Vec::new();
        let mut alerts = crate::stream_selection::ScreenAlerts::default();
        let mut tick = tokio::time::interval(Duration::from_millis(25));
        let mut removed = String::new();
        loop {
            tokio::select! {
                event = viewer_events.recv() => match event.unwrap().event {
                    Event::ScreenStarted(owner) => {
                        let start = alerts.started(&screens, &owner);
                        assert!(!start || removed.is_empty(), "A screen switch repeated the start cue");
                    }
                    Event::StreamAdded(stream) if stream.kind == VideoKind::Screen => screens.push(stream),
                    Event::StreamRemoved(id) => {
                        alerts.remove(&mut screens, &id, Instant::now());
                        removed = id;
                    }
                    _ => {}
                },
                _ = tick.tick() => if !alerts.finished(Instant::now()).is_empty() {
                    return removed;
                },
            }
        }
    });
    viewer.commands.send(Command::Connect {
        generation: 1,
        code: code.clone(),
        guest_name: Some("Synthetic viewer".into()),
    })?;
    let preview = crate::local_preview::State::default();
    let (sender, receiver) = async_channel::unbounded();
    let events = Events {
        generation: 1,
        sender,
    };
    let camera = NativeVideoSource::new(
        VideoResolution {
            width: 320,
            height: 180,
        },
        false,
    );
    let webcam = room
        .local_participant()
        .publish_track(
            LocalTrack::Video(LocalVideoTrack::create_video_track(
                "Camera",
                RtcVideoSource::Native(camera.clone()),
            )),
            video::camera_options(camera.video_resolution()),
        )
        .await?;
    let mut sharing = publish(
        &room,
        synthetic_screen(Quality::FullHd30, 320, 180),
        "Screen",
        None,
        PublishContext {
            audio_faults: mpsc::unbounded_channel().0,
            events: &events,
            preview: &preview,
        },
    )
    .await?;
    let mut previous = check_screen(&room, &viewer, Quality::FullHd30, (320, 180)).await?;
    for (quality, reuse) in [
        (Quality::FullHd30, false), // Small window to full screen needs a thumbnail.
        (Quality::FullHd30, true),
        (Quality::FullHd60, false),
        (Quality::QuadHd30, false),
    ] {
        let (w, h) = quality.dimensions();
        sharing
            .replace_screen(
                &room,
                synthetic_screen(quality, w as i32, h as i32),
                "New screen",
                &preview,
            )
            .await?;
        let sid = check_screen(&room, &viewer, quality, (w, h)).await?;
        assert_eq!(previous == sid, reuse);
        previous = sid;
    }
    let mut sharing = Some(sharing);
    let mut extra = Vec::new();
    for count in 3..=5 {
        extra.push(guest(&server, &code, &mut workers).await?);
        timeout(Duration::from_secs(5), async {
            while connection_count(&room) != count {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await?;
        enforce_room_limit(&room, &mut sharing, &events, &preview).await;
        if count <= 4 {
            assert_eq!(sharing.as_ref().unwrap().track.sid().as_str(), previous);
            assert!(receiver.is_empty());
        }
    }
    assert!(matches!(receiver.try_recv()?.event, Event::ScreenLimited));
    let final_screen = check_screen(&room, &viewer, Quality::FullHd30, (1920, 1080)).await?;
    assert_ne!(final_screen, previous);
    assert!(
        room.local_participant()
            .track_publications()
            .contains_key(&webcam.sid())
    );
    unpublish(&room, &mut sharing, &events).await;
    let stopped = timeout(Duration::from_secs(5), first_stop).await??;
    assert_eq!(
        stopped, final_screen,
        "The viewer announced a stop during a switch"
    );
    viewer.commands.send(Command::Leave)?;
    for guest in extra {
        guest.close().await?;
    }
    room.close().await?;
    Ok(())
}
