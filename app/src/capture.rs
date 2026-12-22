use anyhow::{Context, bail};
use livekit::webrtc::{
    desktop_capturer::{
        CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
    },
    prelude::{VideoFrame, VideoResolution, VideoRotation},
    video_frame::VideoBuffer,
    video_source::native::NativeVideoSource,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use telinha_shared::Quality;

mod convert;
#[cfg(target_os = "windows")]
mod window;

#[derive(Clone, Debug)]
pub struct Source {
    pub id: Option<u64>,
    pub name: String,
    pub kind: DesktopCaptureSourceType,
}
impl Source {
    pub fn supports_audio(&self) -> bool {
        cfg!(target_os = "windows") && self.kind == DesktopCaptureSourceType::Window
    }
}

/// macOS and Wayland let the person choose in a system dialog instead of
/// exposing windows and displays to the app.
pub fn uses_system_picker() -> bool {
    cfg!(target_os = "macos")
        || (cfg!(target_os = "linux")
            && std::env::var_os("WAYLAND_DISPLAY").is_some()
            && std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland"))
}

pub fn sources() -> anyhow::Result<Vec<Source>> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if uses_system_picker() {
        // The system picker lists both windows and displays. It also handles
        // permission without relying on a stale macOS display list.
        return Ok(vec![Source {
            id: None,
            name: tr!(capture.system_picker).into(),
            kind: DesktopCaptureSourceType::Generic,
        }]);
    }
    let mut result = Vec::new();
    for kind in [
        DesktopCaptureSourceType::Window,
        DesktopCaptureSourceType::Screen,
    ] {
        let capturer = DesktopCapturer::new(DesktopCapturerOptions::new(kind))
            .context(tr!(capture.list_permission))?;
        for (index, source) in capturer.get_source_list().into_iter().enumerate() {
            let name = if source.title().is_empty() {
                tr!(capture.screen_number, number = index + 1)
            } else {
                source.title()
            };
            result.push(Source {
                id: Some(source.id()),
                name,
                kind,
            });
        }
    }
    Ok(result)
}

pub struct Capture {
    pub source: NativeVideoSource,
    pub frames: Arc<AtomicU64>,
    pub control: crate::adaptive::Control,
    stop: Arc<AtomicBool>,
    output: Arc<parking_lot::Mutex<FrameOutput>>,
}

// The native thread and its callback read the same destination and cadence.
// A new publication gets its own controller so a late stats sample or frame
// from the old publication cannot change the new profile.
struct FrameOutput {
    source: Option<NativeVideoSource>,
    control: crate::adaptive::Control,
    input_size: (u32, u32),
}

impl FrameOutput {
    fn shared(control: crate::adaptive::Control) -> Arc<parking_lot::Mutex<Self>> {
        Arc::new(parking_lot::Mutex::new(Self {
            source: None,
            control,
            input_size: (0, 0),
        }))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct StopOnDrop(Option<Arc<AtomicBool>>);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(stop) = &self.0 {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

// The native callback runs outside Tokio, including on threads owned by WebRTC.
// Keep the frame pipeline separate so it can also be exercised without screen access.
struct FramePublisher {
    runtime: tokio::runtime::Handle,
    cadence: crate::adaptive::Cadence,
    frames: Arc<AtomicU64>,
    ready: Option<tokio::sync::oneshot::Sender<NativeVideoSource>>,
    converter: convert::Converter,
    output: Arc<parking_lot::Mutex<FrameOutput>>,
}

impl FramePublisher {
    fn publish_bgra(&mut self, w: i32, h: i32, stride: u32, data: &[u8]) -> anyhow::Result<()> {
        let started = Instant::now();
        // Keep an in-flight frame on its original source if the publication
        // changes while conversion is running.
        let (source, control) = {
            let output = self.output.lock();
            (output.source.clone(), output.control.clone())
        };
        let profile = control.profile();
        if !self.cadence.accepts(started, profile.fps) {
            return Ok(());
        }
        let buffer =
            self.converter
                .convert_to(w, h, stride, data, (profile.width, profile.height))?;
        // NativeVideoSource starts a Tokio keepalive task on its first frame.
        // Enter on the actual callback thread, not only on the spawning thread.
        let _runtime = self.runtime.enter();
        let (width, height) = (buffer.width(), buffer.height());
        let native = {
            let mut output = self.output.lock();
            // Keep the unscaled size for upgrades, including after a resize.
            output.input_size = (w as u32, h as u32);
            source.unwrap_or_else(|| {
                let source = NativeVideoSource::new(VideoResolution { width, height }, true);
                output.source = Some(source.clone());
                source
            })
        };
        // A zero timestamp lets LiveKit use its clock, also used by its keepalive.
        native.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buffer));
        self.frames.fetch_add(1, Ordering::Relaxed);
        control.prepared(width, height, started.elapsed());
        if let Some(tx) = self.ready.take() {
            let _ = tx.send(native);
        }
        Ok(())
    }
}

fn capture_callback(
    stop: &AtomicBool,
    faults: &tokio::sync::mpsc::UnboundedSender<String>,
    callback: impl FnOnce() -> anyhow::Result<()>,
) {
    // Rust must never unwind through the SDK's C++ callback: cxx aborts the app.
    let error = match catch_unwind(AssertUnwindSafe(callback)) {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(_) => tr!(capture.frame_failed).into(),
    };
    stop.store(true, Ordering::Relaxed);
    tracing::error!("{error}");
    let _ = faults.send(error);
}

impl Capture {
    /// Prepare the sender dimensions without disturbing the running capture.
    pub fn source_for(&self, quality: Quality) -> NativeVideoSource {
        let (w, h) = self.output.lock().input_size;
        let (width, height) = quality.fit(w, h);
        NativeVideoSource::new(VideoResolution { width, height }, true)
    }

    pub fn set_quality(&mut self, quality: Quality, source: NativeVideoSource) {
        self.control = crate::adaptive::Control::new(quality);
        self.redirect(source);
    }

    fn redirect(&mut self, source: NativeVideoSource) {
        let mut output = self.output.lock();
        output.source = Some(source.clone());
        output.control = self.control.clone();
        self.source = source;
    }

    /// Redirect the running capture to a smaller source without reopening the
    /// system picker. LiveKit reads the source dimensions at publication time.
    pub fn limit_to_full_hd(&mut self) {
        self.control.limit_to_full_hd();
        // Negotiate for the full ceiling even if adaptive capture is currently
        // sending smaller frames. This keeps the thumbnail after recovery.
        self.redirect(self.source_for(Quality::FullHd30));
    }

    /// Commit a prepared capture to the existing published track. Preparation
    /// uses a separate source, so canceling never changes what viewers receive.
    pub fn replace(&mut self, previous: &Self) {
        self.control.preserve_profile(&previous.control);
        previous.stop.store(true, Ordering::Relaxed);
        self.redirect(previous.source.clone());
    }

    pub async fn start(
        choice: Source,
        quality: Quality,
        faults: tokio::sync::mpsc::UnboundedSender<String>,
    ) -> anyhow::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut guard = StopOnDrop(Some(stop.clone()));
        let frames = Arc::new(AtomicU64::new(0));
        let control = crate::adaptive::Control::new(quality);
        let output = FrameOutput::shared(control.clone());
        let thread_output = output.clone();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let thread_stop = stop.clone();
        let thread_frames = frames.clone();
        let runtime = tokio::runtime::Handle::current();
        std::thread::Builder::new()
            .name("telinha-capture".into())
            .spawn(move || {
                let result = (|| -> anyhow::Result<()> {
                    #[cfg(target_os = "windows")]
                    let window = window::Target::for_source(&choice)?;
                    let mut options = DesktopCapturerOptions::new(choice.kind);
                    options.set_include_cursor(true);
                    let mut capturer =
                        DesktopCapturer::new(options).context(tr!(capture.start_failed))?;
                    let source = if let Some(id) = choice.id {
                        Some(
                            capturer
                                .get_source_list()
                                .into_iter()
                                .find(|s| s.id() == id)
                                .context(tr!(capture.window_closed))?,
                        )
                    } else {
                        None
                    };
                    let callback_stop = thread_stop.clone();
                    let mut publisher = FramePublisher {
                        runtime,
                        cadence: crate::adaptive::Cadence::default(),
                        frames: thread_frames,
                        ready: Some(ready_tx),
                        converter: convert::Converter::default(),
                        output: thread_output.clone(),
                    };
                    let callback_faults = faults.clone();
                    capturer.start_capture(source, move |result| {
                        if callback_stop.load(Ordering::Relaxed) {
                            return;
                        }
                        capture_callback(&callback_stop, &callback_faults, || {
                            let frame = match result {
                                Ok(frame) => frame,
                                Err(CaptureError::Temporary) => return Ok(()),
                                Err(CaptureError::Permanent) => bail!(tr!(capture.ended)),
                            };
                            publisher.publish_bgra(
                                frame.width(),
                                frame.height(),
                                frame.stride(),
                                frame.data(),
                            )
                        });
                    });
                    #[cfg(target_os = "windows")]
                    let mut checked_window = Instant::now() - Duration::from_secs(1);
                    while !thread_stop.load(Ordering::Relaxed) {
                        // WGC may return temporary errors or its last frame after
                        // a game window closes. Verify the original HWND/owner;
                        // a static image or a minimized window is still valid.
                        #[cfg(target_os = "windows")]
                        if checked_window.elapsed() >= Duration::from_millis(250) {
                            if let Some(window) = &window {
                                window.check()?;
                            }
                            checked_window = Instant::now();
                        }
                        let before = Instant::now();
                        capturer.capture_frame();
                        let fps = thread_output.lock().control.profile().fps;
                        let period = Duration::from_secs_f64(1.0 / fps as f64);
                        if let Some(wait) = period.checked_sub(before.elapsed()) {
                            std::thread::sleep(wait);
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    thread_stop.store(true, Ordering::Relaxed);
                    let _ = faults.send(error.to_string());
                }
            })?;
        let source = match tokio::time::timeout(Duration::from_secs(45), ready_rx).await {
            Ok(Ok(source)) => source,
            Ok(Err(_)) => bail!(tr!(capture.permission_required)),
            Err(_) => bail!(tr!(capture.timeout)),
        };
        // Disarm cancellation only after the owner has been constructed.
        let capture = Self {
            source,
            frames,
            control,
            stop,
            output,
        };
        guard.0.take();
        Ok(capture)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn prepared(quality: Quality, width: i32, height: i32) -> (FramePublisher, Capture) {
        let control = crate::adaptive::Control::new(quality);
        let output = FrameOutput::shared(control.clone());
        let frames = Arc::new(AtomicU64::new(0));
        let mut publisher = FramePublisher {
            runtime: tokio::runtime::Handle::current(),
            cadence: crate::adaptive::Cadence::default(),
            frames: frames.clone(),
            ready: None,
            converter: convert::Converter::default(),
            output: output.clone(),
        };
        let pixels = vec![255; (width * height * 4) as usize];
        publisher
            .publish_bgra(width, height, width as u32 * 4, &pixels)
            .unwrap();
        let source = output.lock().source.clone().unwrap();
        let capture = Capture {
            source,
            frames,
            control,
            stop: Arc::new(AtomicBool::new(false)),
            output,
        };
        (publisher, capture)
    }

    // Keep feeding the capture callback, including after the session redirects
    // it to a new source. No desktop capturer or system picker is opened.
    pub(crate) fn synthetic_screen(quality: Quality, width: i32, height: i32) -> Capture {
        let (mut publisher, capture) = prepared(quality, width, height);
        let stop = capture.stop.clone();
        tokio::spawn(async move {
            let mut pixels = vec![180; (width * height * 4) as usize];
            // Supply enough input for a live 30 -> 60 fps upgrade. The
            // callback applies the actual frame rate of the active profile.
            let mut tick = tokio::time::interval(Duration::from_secs_f64(1. / 60.));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Give the encoder motion at the selected cadence. A solid color
            // can leave bandwidth estimation stalled on the thumbnail.
            let stripe = width as usize * 4 * 12;
            let mut offset = 0;
            while !stop.load(Ordering::Relaxed) {
                tick.tick().await;
                let end = (offset + stripe).min(pixels.len());
                pixels[offset..end].fill(48);
                publisher
                    .publish_bgra(width, height, width as u32 * 4, &pixels)
                    .unwrap();
                pixels[offset..end].fill(180);
                offset = end % pixels.len();
            }
        });
        capture
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn prepared_capture_does_not_replace_video_until_committed() {
        use futures_util::StreamExt;
        use livekit::{
            track::LocalVideoTrack,
            webrtc::{
                video_frame::native::VideoFrameBufferExt, video_source::RtcVideoSource,
                video_stream::native::NativeVideoStream,
            },
        };
        let (mut original, current) = prepared(Quality::FullHd30, 32, 32);
        let track = LocalVideoTrack::create_video_track(
            "Synthetic switch",
            RtcVideoSource::Native(current.source.clone()),
        );
        let mut frames = NativeVideoStream::new(track.rtc_track());
        let (_, canceled) = prepared(Quality::FullHd30, 32, 32);
        drop(canceled);
        assert!(!current.stop.load(Ordering::Relaxed));
        original.cadence = crate::adaptive::Cadence::default();
        original.publish_bgra(32, 32, 128, &[255; 4096]).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(2), frames.next())
                .await
                .unwrap()
                .is_some()
        );
        let (mut next, mut replacement) = prepared(Quality::FullHd30, 32, 32);
        replacement.replace(&current);
        assert!(current.stop.load(Ordering::Relaxed));
        drop(current);
        next.cadence = crate::adaptive::Cadence::default();
        let red: Vec<u8> = [0, 0, 255, 255].into_iter().cycle().take(4096).collect();
        next.publish_bgra(32, 32, 128, &red).unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(frame) = frames.next().await {
                let buffer = frame.buffer.to_i420();
                let (w, h) = (buffer.width(), buffer.height());
                let mut bgra = vec![0; (w * h * 4) as usize];
                buffer.to_argb(
                    livekit::webrtc::prelude::VideoFormatType::ARGB,
                    &mut bgra,
                    w * 4,
                    w as i32,
                    h as i32,
                );
                if bgra[2] > 180 && bgra[0] < 80 && bgra[1] < 80 {
                    return;
                }
            }
            panic!("Existing video track ended during source replacement");
        })
        .await
        .expect("Existing published source did not receive the replacement pixels");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn live_quality_uses_unscaled_frames_and_commits_only_after_publication() {
        let (mut callback, mut capture) = prepared(Quality::Hd60, 2560, 1440);
        let original = capture.control.clone();
        assert_eq!(original.status().width, 1280);

        // A failed publication simply drops its candidate source. The old
        // callback must still prepare frames at the original limit.
        drop(capture.source_for(Quality::QuadHd30));
        let pixels = vec![120; 2560 * 1440 * 4];
        callback.cadence = crate::adaptive::Cadence::default();
        callback
            .publish_bgra(2560, 1440, 2560 * 4, &pixels)
            .unwrap();
        assert_eq!(capture.control.ceiling(), Quality::Hd60);
        assert_eq!(capture.control.status().width, 1280);

        for quality in [
            Quality::QuadHd30,
            Quality::FullHd30,
            Quality::FullHd60,
            Quality::Hd60,
        ] {
            let source = capture.source_for(quality);
            let resolution = source.video_resolution();
            assert_eq!((resolution.width, resolution.height), quality.dimensions());
            capture.set_quality(quality, source);
            assert_eq!(callback.output.lock().control.profile().fps, quality.fps());
            callback.cadence = crate::adaptive::Cadence::default();
            callback
                .publish_bgra(2560, 1440, 2560 * 4, &pixels)
                .unwrap();
            let status = capture.control.status();
            assert_eq!((status.width, status.height), quality.dimensions());
            assert_eq!(original.status().width, 1280);
            assert!(!capture.stop.load(Ordering::Relaxed));
        }
        assert_eq!(capture.frames.load(Ordering::Relaxed), 6);

        // A resized window should neither retain the old aspect ratio nor be
        // upscaled to the maximum dimensions of a larger profile.
        callback.cadence = crate::adaptive::Cadence::default();
        callback.publish_bgra(960, 600, 960 * 4, &pixels).unwrap();
        let size = capture.source_for(Quality::FullHd60).video_resolution();
        assert_eq!((size.width, size.height), (960, 600));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn room_limit_redirects_live_quad_hd_frames_without_reopening_capture() {
        use futures_util::StreamExt;
        use livekit::{
            track::LocalVideoTrack,
            webrtc::{video_source::RtcVideoSource, video_stream::native::NativeVideoStream},
        };
        let (mut callback, mut capture) = prepared(Quality::QuadHd30, 2560, 1440);
        let initial = capture.source.video_resolution();
        assert_eq!((initial.width, initial.height), (2560, 1440));
        capture.limit_to_full_hd();
        assert_eq!(capture.control.ceiling(), Quality::FullHd30);
        assert!(!capture.stop.load(Ordering::Relaxed));
        let size = capture.source.video_resolution();
        assert_eq!((size.width, size.height), (1920, 1080));

        let track = LocalVideoTrack::create_video_track(
            "Synthetic room limit",
            RtcVideoSource::Native(capture.source.clone()),
        );
        let mut frames = NativeVideoStream::new(track.rtc_track());
        callback.cadence = crate::adaptive::Cadence::default();
        callback
            .publish_bgra(2560, 1440, 2560 * 4, &vec![64; 2560 * 1440 * 4])
            .unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(3), frames.next())
            .await
            .expect("Running capture did not reach the new track")
            .unwrap();
        assert_eq!((frame.buffer.width(), frame.buffer.height()), (1920, 1080));
        assert_eq!(capture.frames.load(Ordering::Relaxed), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn resolution_changes_keep_the_original_video_track_and_ultrawide_ratio() {
        use futures_util::StreamExt;
        use livekit::{
            track::LocalVideoTrack,
            webrtc::{video_source::RtcVideoSource, video_stream::native::NativeVideoStream},
        };
        let (mut publisher, capture) = prepared(Quality::FullHd60, 3440, 1440);
        let pixels = vec![255; 3440 * 1440 * 4];
        let track = LocalVideoTrack::create_video_track(
            "Adaptive synthetic ultrawide",
            RtcVideoSource::Native(capture.source.clone()),
        );
        let mut frames = NativeVideoStream::new(track.rtc_track());
        // The same callback reads its controller on every frame. Change its
        // profile without replacing the NativeVideoSource or track.
        // libwebrtc aligns delivered dimensions to four pixels; I420 preparation
        // only needs two, so the prepared 1482×620 and 2224×930 round down.
        for (quality, expected) in [
            (Quality::Hd60, (1480, 620)),
            (Quality::FullHd60, (2224, 928)),
        ] {
            publisher.output.lock().control = crate::adaptive::Control::new(quality);
            publisher.cadence = crate::adaptive::Cadence::default();
            publisher
                .publish_bgra(3440, 1440, 3440 * 4, &pixels)
                .unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                while let Some(frame) = frames.next().await {
                    if (frame.buffer.width(), frame.buffer.height()) == expected {
                        return;
                    }
                }
                panic!("The original track ended while adapting resolution");
            })
            .await
            .expect("The original video track must receive adapted dimensions");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn first_capture_frame_on_native_thread_initializes_livekit() {
        let frames = Arc::new(AtomicU64::new(0));
        let (ready, received) = tokio::sync::oneshot::channel();
        let mut publisher = FramePublisher {
            runtime: tokio::runtime::Handle::current(),
            cadence: crate::adaptive::Cadence::default(),
            frames: frames.clone(),
            ready: Some(ready),
            converter: convert::Converter::default(),
            output: FrameOutput::shared(crate::adaptive::Control::new(Quality::FullHd30)),
        };
        // ScreenCaptureKit and the Windows capturer call from a plain native thread.
        // Odd dimensions and row padding also exercise conversion and resizing.
        std::thread::spawn(move || {
            assert!(tokio::runtime::Handle::try_current().is_err());
            publisher
                .publish_bgra(321, 181, 1312, &vec![255; 1312 * 181])
                .unwrap();
            publisher.cadence = crate::adaptive::Cadence::default();
            publisher
                .publish_bgra(320, 180, 1280, &vec![255; 1280 * 180])
                .unwrap();
            assert!(tokio::runtime::Handle::try_current().is_err());
        })
        .join()
        .expect("capturing must not panic outside Tokio");
        assert!(received.await.is_ok());
        assert_eq!(frames.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn callback_panics_become_a_recoverable_capture_error() {
        let stop = AtomicBool::new(false);
        let (faults, mut errors) = tokio::sync::mpsc::unbounded_channel();
        capture_callback(&stop, &faults, || panic!("injected frame failure"));
        assert!(stop.load(Ordering::Relaxed));
        assert!(
            errors
                .try_recv()
                .unwrap()
                .contains("Tente compartilhar de novo")
        );
    }
}
