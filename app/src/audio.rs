use anyhow::Context;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use futures_util::StreamExt;
use livekit::{track::RemoteAudioTrack, webrtc::audio_stream::native::NativeAudioStream};
use parking_lot::Mutex;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

#[cfg(target_os = "windows")]
mod desktop;
#[cfg(any(target_os = "windows", test))]
mod mix;
mod playback;
#[cfg(any(target_os = "windows", test))]
mod policy;
#[cfg(target_os = "windows")]
mod target;

/// A window-backed application selected independently from the video source.
/// PID and creation time bind a selection to one process even if a window ID is reused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Application {
    pub window_id: u64,
    pub process_id: u32,
    pub created_at: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Application(Application),
    Desktop,
}

/// Called alongside window enumeration on a background worker, never while rendering.
pub fn applications(sources: &[crate::capture::Source]) -> Vec<Application> {
    #[cfg(target_os = "windows")]
    {
        target::applications(sources)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = sources;
        Vec::new()
    }
}

/// Feed the SDK's 10 ms audio clock from irregular device arrivals. After a
/// quiet device resumes, allow two more blocks to arrive before starting it.
pub async fn feed_source(
    source: &livekit::webrtc::audio_source::native::NativeAudioSource,
    blocks: async_channel::Receiver<Vec<i16>>,
) -> anyhow::Result<()> {
    use livekit::webrtc::audio_frame::AudioFrame;
    use std::{borrow::Cow, time::Duration};
    use tokio::time::Instant;

    let mut last = None;
    while let Ok(data) = blocks.recv().await {
        if last.is_none_or(|last: Instant| last.elapsed() >= Duration::from_millis(40))
            && blocks.len() < 2
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        source
            .capture_frame(&AudioFrame {
                data: Cow::Owned(data),
                sample_rate: 48000,
                num_channels: 2,
                samples_per_channel: 480,
            })
            .await?;
        last = Some(Instant::now());
    }
    Ok(())
}

/// One bounded playback buffer per remote participant; never capture the mic.
pub async fn play(
    track: RemoteAudioTrack,
    volume: Arc<AtomicU32>,
    selected: Arc<Mutex<Option<String>>>,
    participant: String,
) -> anyhow::Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    struct Stop(Arc<AtomicBool>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let _guard = Stop(stop.clone());
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("telinha-playback".into())
        .spawn(move || {
            let start = || -> anyhow::Result<_> {
                let device = cpal::default_host()
                    .default_output_device()
                    .context("Nenhuma saída de áudio encontrada.")?;
                let supported = device.default_output_config()?;
                let format = supported.sample_format();
                let config: cpal::StreamConfig = supported.into();
                let (input, output) = playback::buffer(config.sample_rate.0, config.channels);
                fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
                    device: &cpal::Device,
                    config: &cpal::StreamConfig,
                    mut output: playback::Output,
                    volume: Arc<AtomicU32>,
                ) -> Result<cpal::Stream, cpal::BuildStreamError> {
                    device.build_output_stream(
                        config,
                        move |out: &mut [T], _| {
                            let gain = f32::from_bits(volume.load(Ordering::Relaxed));
                            output.render(out, gain, T::from_sample);
                        },
                        |error| tracing::warn!("Saída de áudio interrompida: {error}"),
                        None,
                    )
                }
                let stream = match format {
                    cpal::SampleFormat::F32 => stream::<f32>(&device, &config, output, volume)?,
                    cpal::SampleFormat::I16 => stream::<i16>(&device, &config, output, volume)?,
                    cpal::SampleFormat::U16 => stream::<u16>(&device, &config, output, volume)?,
                    _ => anyhow::bail!("Formato da saída de áudio não suportado."),
                };
                stream.play()?;
                Ok((stream, config, input))
            };
            match start() {
                Ok((stream, config, input)) => {
                    let _ = tx.send(Ok((config.sample_rate.0, config.channels, input)));
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    drop(stream);
                }
                Err(error) => {
                    let _ = tx.send(Err(error.to_string()));
                }
            }
        })?;
    let (rate, channels, mut input) = rx.await?.map_err(anyhow::Error::msg)?;
    let mut audio = NativeAudioStream::new(track.rtc_track(), rate as i32, channels as i32);
    while let Some(frame) = audio.next().await {
        if selected.lock().as_deref() != Some(&participant) {
            input.discard_queued();
            continue;
        }
        input.push(&frame.data);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub mod windows {
    use super::*;
    use livekit::webrtc::audio_source::{AudioSourceOptions, native::NativeAudioSource};
    use std::time::Duration;
    use wasapi::{AudioClient, Direction, SampleType, StreamMode, WaveFormat};

    pub(super) struct Com;
    impl Com {
        pub(super) fn init() -> anyhow::Result<Self> {
            wasapi::initialize_mta().ok()?;
            Ok(Self)
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            wasapi::deinitialize();
        }
    }

    /// All WASAPI interfaces stay on the MTA worker that opened them.
    pub(super) fn capture_process(
        pid: u32,
        active: impl Fn() -> bool,
        check_alive: impl Fn() -> anyhow::Result<()>,
        started: impl FnOnce(),
        mut packet: impl FnMut(&[u8]),
    ) -> anyhow::Result<()> {
        if !active() {
            return Ok(());
        }
        check_alive()?;
        let mut client = AudioClient::new_application_loopback_client(pid, true)?;
        client.initialize_client(
            &WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None),
            Direction::Capture,
            StreamMode::EventsShared {
                autoconvert: true,
                buffer_duration_hns: 0,
            },
            None,
        )?;
        let event = client.set_get_eventhandle()?;
        let capture = client.get_audiocaptureclient()?;
        // Activation can finish after a source switch or a timeout.
        if !active() {
            return Ok(());
        }
        check_alive()?;
        client.start_stream()?;
        let result = (|| -> anyhow::Result<()> {
            check_alive()?;
            started();
            let mut bytes = Vec::new();
            while active() {
                check_alive()?;
                let frames = capture.get_next_packet_size()?.unwrap_or(0);
                if frames == 0 {
                    let _ = event.wait_for_event(20);
                    continue;
                }
                bytes.resize(frames as usize * 8, 0); // stereo float32
                let (read, _) = capture.read_from_device(&mut bytes)?;
                if read > 0 && active() {
                    packet(&bytes[..read as usize * 8]);
                }
                // One wake-up can cover several packets. Drain them before waiting.
            }
            Ok(())
        })();
        let stopped = client.stop_stream();
        result?;
        stopped?;
        Ok(())
    }

    pub(super) struct Delivery {
        sender: async_channel::Sender<Vec<i16>>,
        dropped: u64,
    }

    impl Delivery {
        pub(super) fn is_closed(&self) -> bool {
            self.sender.is_closed()
        }

        pub(super) fn send(&mut self, block: Vec<i16>) {
            // Retain current audio on a long encoder stall. Short scheduling
            // delays fit in the bounded 120 ms queue.
            if let Ok(Some(_)) = self.sender.force_send(block) {
                self.dropped += 1;
                if self.dropped.is_power_of_two() {
                    tracing::warn!(
                        dropped_blocks = self.dropped,
                        "Fila de envio de áudio cheia"
                    );
                }
            }
        }
    }

    pub struct ProcessAudio {
        pub source: NativeAudioSource,
        stop: Arc<AtomicBool>,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for ProcessAudio {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.task.abort();
        }
    }

    impl ProcessAudio {
        pub async fn start(
            selection: Source,
            faults: tokio::sync::mpsc::UnboundedSender<String>,
        ) -> anyhow::Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
            let delivery_stop = stop.clone();
            let delivery_faults = faults.clone();
            let (pcm_tx, pcm_rx) = async_channel::bounded(12);
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            let source = NativeAudioSource::new(
                AudioSourceOptions {
                    echo_cancellation: false,
                    noise_suppression: false,
                    auto_gain_control: false,
                },
                48000,
                2,
                100,
            );
            std::thread::Builder::new()
                .name("telinha-process-audio".into())
                .spawn(move || {
                    let mut ready_tx = Some(ready_tx);
                    let result = (|| -> anyhow::Result<()> {
                        let _com = Com::init()?;
                        let mut delivery = Delivery {
                            sender: pcm_tx,
                            dropped: 0,
                        };
                        let application = match selection {
                            Source::Desktop => {
                                return desktop::run(&worker_stop, &mut delivery, &mut ready_tx);
                            }
                            Source::Application(application) => application,
                        };
                        // Open and keep the original process on this worker. Never resolve a
                        // stale window into a different application's PID or use system loopback.
                        let target = target::Target::open(&application)?;
                        let mut blocks = mix::PcmBlocks::default();
                        capture_process(
                            target.process_id(),
                            || !worker_stop.load(Ordering::Relaxed),
                            || target.check_alive(),
                            || {
                                if let Some(tx) = ready_tx.take() {
                                    let _ = tx.send(Ok(()));
                                }
                            },
                            |packet| blocks.push(packet, |block| delivery.send(block)),
                        )
                    })();
                    if let Err(error) = result {
                        if worker_stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let message = format!("Não deu pra capturar o áudio escolhido: {error}");
                        if let Some(tx) = ready_tx.take() {
                            let _ = tx.send(Err(message));
                        } else {
                            let _ = faults.send(message);
                        }
                    }
                })?;
            let audio_source = source.clone();
            let task = tokio::spawn(async move {
                if let Err(error) = feed_source(&audio_source, pcm_rx).await
                    && !delivery_stop.swap(true, Ordering::Relaxed)
                {
                    let _ = delivery_faults.send(format!(
                        "O envio de áudio foi interrompido. Escolha o aplicativo novamente: {error}"
                    ));
                }
            });
            let capture = Self { source, stop, task };
            tokio::time::timeout(Duration::from_secs(10), ready_rx)
                .await
                .context("A captura de áudio demorou demais.")?
                .context("Não deu pra iniciar o áudio escolhido.")?
                .map_err(anyhow::Error::msg)?;
            Ok(capture)
        }
    }
}
