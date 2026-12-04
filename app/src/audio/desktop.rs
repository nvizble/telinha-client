//! Windows desktop audio with native Discord/Telinha excluded. WASAPI's process
//! loopback can include/exclude only one tree, so capture disjoint allowed trees
//! and mix them. Never fall back to unfiltered endpoint/system loopback.
use super::{
    mix, policy, target,
    windows::{Com, Delivery, capture_process},
};
use ::windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};
use anyhow::{bail, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use wasapi::{AudioClient, DeviceEnumerator, Direction, SessionState};

struct Snapshot(HANDLE);
impl Drop for Snapshot {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn processes() -> anyhow::Result<BTreeMap<u32, mix::Process>> {
    let snapshot = Snapshot(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?);
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    unsafe { Process32FirstW(snapshot.0, &mut entry) }?;
    let mut result = BTreeMap::new();
    loop {
        let name = String::from_utf16_lossy(
            &entry.szExeFile[..entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len())],
        );
        let process = target::Process::open(entry.th32ProcessID).ok();
        // Inaccessible processes cannot become capture roots. Creation times also
        // keep a recycled PID from becoming a parent of an unrelated application.
        result.insert(
            entry.th32ProcessID,
            mix::Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                created_at: process.as_ref().map_or(0, |p| p.created_at),
                allowed: process
                    .as_ref()
                    .is_some_and(|p| p.check_audio_allowed().is_ok()),
                echo: entry.th32ProcessID == std::process::id() || policy::echo_executable(&name),
            },
        );
        if unsafe { Process32NextW(snapshot.0, &mut entry) }.is_err() {
            break;
        }
    }
    // Windows' idle process has PID/parent 0. Do not treat it as a cycle in every
    // root process's ancestry; it cannot own a usable application audio stream.
    result.remove(&0);
    Ok(result)
}

fn sessions() -> anyhow::Result<BTreeSet<u32>> {
    let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
    let mut pids = BTreeSet::new();
    for index in 0..devices.get_nbr_devices()? {
        let Ok(device) = devices.get_device_at_index(index) else {
            continue;
        };
        let Ok(manager) = device.get_iaudiosessionmanager() else {
            continue;
        };
        let Ok(sessions) = manager.get_audiosessionenumerator() else {
            continue;
        };
        for index in 0..sessions.get_count()? {
            let Ok(session) = sessions.get_session(index) else {
                continue;
            };
            // Inactive sessions stay prepared so resuming a game does not require
            // another click. System sounds (PID 0) have no capturable app tree.
            if matches!(
                session.get_state(),
                Ok(SessionState::Active | SessionState::Inactive)
            ) && let Ok(pid) = session.get_process_id()
                && pid != 0
            {
                pids.insert(pid);
            }
        }
    }
    Ok(pids)
}

type Roots = BTreeSet<(u32, u64)>;

// Scanning sessions and executable paths can take several audio periods.
// The capture and mixer clocks must both keep running during that scan.
fn discover() -> anyhow::Result<async_channel::Receiver<anyhow::Result<(Instant, Roots)>>> {
    let (sender, receiver) = async_channel::bounded(1);
    std::thread::Builder::new().name("telinha-audio-devices".into()).spawn(move || {
        let scan = || -> anyhow::Result<()> {
            let _com = Com::init()?;
            while !sender.is_closed() {
                let at = Instant::now();
                let roots = mix::roots(&sessions()?, &processes()?);
                ensure!(roots.len() <= 32,
                    "Há aplicativos demais para misturar o áudio. Feche alguns ou escolha Outro app.");
                if sender.send_blocking(Ok((at, roots))).is_err() { break; }
                std::thread::sleep(Duration::from_secs(1));
            }
            Ok(())
        };
        if let Err(error) = scan() { let _ = sender.send_blocking(Err(error)); }
    })?;
    Ok(receiver)
}

struct Stream {
    packets: async_channel::Receiver<Vec<u8>>,
    status: mpsc::Receiver<anyhow::Result<()>>,
    ready: bool,
    buffer: mix::Buffer,
}

impl Stream {
    fn start(pid: u32, created_at: u64, stop: Arc<AtomicBool>) -> anyhow::Result<Self> {
        let (packets, receiver) = async_channel::bounded(12);
        let (status, events) = mpsc::channel();
        std::thread::Builder::new()
            .name("telinha-audio-loopback".into())
            .spawn(move || {
                let capture = || -> anyhow::Result<()> {
                    let _com = Com::init()?;
                    // A process can exit or its PID can be recycled during enumeration.
                    let Ok(process) = target::Process::open(pid) else {
                        return Ok(());
                    };
                    if process.created_at != created_at {
                        return Ok(());
                    }
                    process.check_audio_allowed()?;
                    let result = capture_process(
                        pid,
                        || !packets.is_closed() && !stop.load(Ordering::Relaxed),
                        || process.check_alive(),
                        || {
                            let _ = status.send(Ok(()));
                        },
                        |packet| {
                            let _ = packets.force_send(packet.to_vec());
                        },
                    );
                    if process.check_alive().is_ok() {
                        result?;
                    }
                    Ok(())
                };
                if let Err(error) = capture() {
                    let _ = status.send(Err(
                        error.context("Não deu pra capturar o áudio do desktop.")
                    ));
                }
            })?;
        Ok(Self {
            packets: receiver,
            status: events,
            ready: false,
            buffer: mix::Buffer::default(),
        })
    }

    fn mix_into(&mut self, output: &mut [f32; mix::SAMPLES]) -> anyhow::Result<bool> {
        loop {
            match self.status.try_recv() {
                Ok(result) => {
                    result?;
                    self.ready = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => return Ok(false),
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        for _ in 0..12 {
            let Ok(packet) = self.packets.try_recv() else {
                break;
            };
            self.buffer.push(&packet);
        }
        self.buffer.add_to(output);
        Ok(true)
    }
}

pub(super) fn run(
    stop: &Arc<AtomicBool>,
    pcm: &mut Delivery,
    ready: &mut Option<oneshot::Sender<Result<(), String>>>,
) -> anyhow::Result<()> {
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    // Validate loopback support even on a silent desktop, without starting a capture.
    drop(AudioClient::new_application_loopback_client(
        std::process::id(),
        true,
    )?);
    let snapshots = discover()?;
    let mut streams = BTreeMap::<(u32, u64), Stream>::new();
    let mut last_scan = None;
    let mut next = Instant::now();
    // A stalled scan must not leave previously allowed process trees audible indefinitely.
    let max_age = Duration::from_secs(3);
    while !stop.load(Ordering::Relaxed) && !pcm.is_closed() {
        match snapshots.try_recv() {
            Ok(result) => {
                let (at, roots) = result?;
                if at.elapsed() <= max_age {
                    last_scan = Some(at);
                    // Drop old receivers (and their queued samples) before adding new roots.
                    streams.retain(|key, _| roots.contains(key));
                    for (pid, created) in roots {
                        if let std::collections::btree_map::Entry::Vacant(slot) =
                            streams.entry((pid, created))
                        {
                            slot.insert(Stream::start(pid, created, stop.clone())?);
                        }
                    }
                }
            }
            Err(async_channel::TryRecvError::Closed) => {
                bail!("A lista de aplicativos de áudio foi interrompida.")
            }
            Err(async_channel::TryRecvError::Empty) => {}
        }
        if last_scan.is_some_and(|at| at.elapsed() > max_age) {
            streams.clear();
            last_scan = None;
        }

        let mut output = [0.; mix::SAMPLES];
        let mut ended = Vec::new();
        for (key, stream) in &mut streams {
            if !stream.mix_into(&mut output)? {
                ended.push(*key);
            }
        }
        for key in ended {
            streams.remove(&key);
        }
        if last_scan.is_some()
            && streams.values().all(|s| s.ready)
            && let Some(ready) = ready.take()
        {
            let _ = ready.send(Ok(()));
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        pcm.send(mix::pcm(&output));
        let now = Instant::now();
        next = mix::next_tick(next, now);
        std::thread::sleep(next.saturating_duration_since(now));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_activation_and_departed_sources_do_not_interrupt_a_playing_source() {
        let (packets, receiver) = async_channel::bounded(12);
        let (status, events) = mpsc::channel();
        let mut playing = Stream {
            packets: receiver,
            status: events,
            ready: false,
            buffer: mix::Buffer::default(),
        };
        let (waiting_packets, receiver) = async_channel::bounded(12);
        let (_waiting_status, events) = mpsc::channel();
        let mut waiting = Stream {
            packets: receiver,
            status: events,
            ready: false,
            buffer: mix::Buffer::default(),
        };
        status.send(Ok(())).unwrap();
        let packet = [0.25_f32.to_le_bytes(), (-0.5_f32).to_le_bytes()]
            .concat()
            .repeat(480);
        for _ in 0..3 {
            packets.try_send(packet.clone()).unwrap();
        }
        for _ in 0..10 {
            packets.try_send(packet.clone()).unwrap();
            let mut out = [0.; mix::SAMPLES];
            assert!(waiting.mix_into(&mut out).unwrap());
            assert!(playing.mix_into(&mut out).unwrap());
            assert_eq!(out[mix::SAMPLES - 2..], [0.25, -0.5]);
        }
        assert!(playing.ready && !waiting.ready);
        drop(waiting);
        assert!(waiting_packets.is_closed());
        drop(status);
        let mut out = [0.; mix::SAMPLES];
        assert!(!playing.mix_into(&mut out).unwrap());
        assert_eq!(out, [0.; mix::SAMPLES]);
    }

    #[test]
    fn real_process_snapshot_excludes_the_current_client_without_opening_audio_devices() {
        let processes = processes().unwrap();
        let own = processes.get(&std::process::id()).unwrap();
        assert!(own.echo);
        assert!(!own.allowed);
        assert!(mix::roots(&[own.pid].into(), &processes).is_empty());
    }
}
