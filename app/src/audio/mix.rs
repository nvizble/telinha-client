//! Bounded, stereo desktop mixer and process-tree selection, independent of WASAPI.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::{Duration, Instant},
};

pub(super) const SAMPLES: usize = 480 * 2; // 10 ms at 48 kHz, stereo.
const RESERVE_BLOCKS: usize = 3;
const MAX_BLOCKS: usize = 10;
const FADE_FRAMES: usize = 96; // 2 ms at 48 kHz.

pub(super) fn next_tick(previous: Instant, now: Instant) -> Instant {
    let period = Duration::from_millis(10);
    let next = previous + period;
    // Recover short scheduler delays on the original 48 kHz timeline.
    // A suspended PC must not send an entire backlog on resume.
    if now.saturating_duration_since(next) >= 3 * period {
        now + period
    } else {
        next
    }
}

#[derive(Default)]
pub(super) struct Buffer {
    samples: VecDeque<f32>,
    playing: bool,
    waiting_ticks: usize,
    attack: usize,
    last: [f32; 2],
    release: usize,
}

impl Buffer {
    pub fn push(&mut self, bytes: &[u8]) {
        // WASAPI packets contain complete stereo frames. Discard malformed tails.
        for frame in bytes.chunks_exact(8) {
            for value in frame.chunks_exact(4) {
                let sample = f32::from_le_bytes(value.try_into().unwrap());
                self.samples
                    .push_back(if sample.is_finite() { sample } else { 0. });
            }
        }
        let overflow = self.samples.len().saturating_sub(SAMPLES * MAX_BLOCKS);
        if overflow > 0 {
            self.samples.drain(..overflow);
            self.attack = 0;
        }
    }

    pub fn add_to(&mut self, output: &mut [f32; SAMPLES]) {
        if !self.playing && !self.samples.is_empty() {
            self.waiting_ticks += 1;
            if self.samples.len() >= SAMPLES * RESERVE_BLOCKS
                || self.waiting_ticks >= RESERVE_BLOCKS
            {
                self.playing = true;
                self.waiting_ticks = 0;
            }
        }
        let count = if self.playing {
            SAMPLES.min(self.samples.len())
        } else {
            0
        };
        let mut samples = self.samples.drain(..count);
        for frame in output[..count].chunks_exact_mut(2) {
            self.attack = (self.attack + 1).min(FADE_FRAMES);
            let gain = self.attack as f32 / FADE_FRAMES as f32;
            for (dst, last) in frame.iter_mut().zip(&mut self.last) {
                *last = samples.next().unwrap() * gain;
                *dst += *last;
            }
        }
        if count > 0 {
            self.release = FADE_FRAMES;
        }
        if count < SAMPLES {
            for frame in output[count..].chunks_exact_mut(2).take(self.release) {
                self.release -= 1;
                let gain = self.release as f32 / FADE_FRAMES as f32;
                frame[0] += self.last[0] * gain;
                frame[1] += self.last[1] * gain;
            }
            self.playing = false;
            self.attack = 0;
        }
    }
}

pub(super) fn pcm(samples: &[f32; SAMPLES]) -> Vec<i16> {
    samples
        .iter()
        .map(|sample| (sample.clamp(-1., 1.) * i16::MAX as f32) as i16)
        .collect()
}

/// WASAPI packet boundaries and WebRTC's 10 ms block boundaries are independent.
#[derive(Default)]
pub(super) struct PcmBlocks(Vec<i16>);

impl PcmBlocks {
    pub fn push(&mut self, bytes: &[u8], mut send: impl FnMut(Vec<i16>)) {
        for frame in bytes.chunks_exact(8) {
            for value in frame.chunks_exact(4) {
                let sample = f32::from_le_bytes(value.try_into().unwrap());
                self.0
                    .push((sample.clamp(-1., 1.) * i16::MAX as f32) as i16);
            }
            if self.0.len() == SAMPLES {
                send(std::mem::replace(&mut self.0, Vec::with_capacity(SAMPLES)));
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Process {
    pub pid: u32,
    pub parent: u32,
    pub created_at: u64,
    pub allowed: bool,
    pub echo: bool,
}

fn lineage(pid: u32, processes: &BTreeMap<u32, Process>) -> Option<Vec<u32>> {
    let mut path = Vec::new();
    let mut current = processes.get(&pid)?;
    loop {
        if path.contains(&current.pid) || path.len() >= 64 {
            return None;
        }
        path.push(current.pid);
        let Some(parent) = processes.get(&current.parent) else {
            break;
        };
        // A recycled parent PID no longer describes this process's ancestry.
        if parent.created_at > current.created_at && current.created_at != 0 {
            break;
        }
        current = parent;
    }
    Some(path)
}

/// Process loopback includes descendants. Do not capture overlapping trees, any
/// call-client tree, or a broader tree that contains a call client.
pub(super) fn roots(
    sessions: &BTreeSet<u32>,
    processes: &BTreeMap<u32, Process>,
) -> BTreeSet<(u32, u64)> {
    let paths: BTreeMap<_, _> = processes
        .keys()
        .filter_map(|pid| lineage(*pid, processes).map(|path| (*pid, path)))
        .collect();
    let candidates: BTreeSet<_> = sessions
        .iter()
        .copied()
        .filter(|pid| {
            let Some(process) = processes.get(pid) else {
                return false;
            };
            let Some(path) = paths.get(pid) else {
                return false;
            };
            process.allowed
                && process.created_at != 0
                && !path.iter().any(|p| processes[p].echo)
                && !processes
                    .values()
                    .any(|p| p.echo && paths.get(&p.pid).is_some_and(|path| path.contains(pid)))
        })
        .collect();
    candidates
        .iter()
        .filter(|pid| {
            !paths[pid]
                .iter()
                .skip(1)
                .any(|parent| candidates.contains(parent))
        })
        .map(|pid| (*pid, processes[pid].created_at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(left: f32, right: f32, frames: usize) -> Vec<u8> {
        [left.to_le_bytes(), right.to_le_bytes()]
            .concat()
            .into_iter()
            .cycle()
            .take(frames * 8)
            .collect()
    }
    #[test]
    fn mixes_without_attenuating_a_single_app_and_preserves_stereo() {
        let mut a = Buffer::default();
        let mut b = Buffer::default();
        a.push(&bytes(0.25, -0.5, 480 * RESERVE_BLOCKS));
        b.push(&bytes(0.5, -0.75, 480 * RESERVE_BLOCKS));
        let mut output = [0.; SAMPLES];
        a.add_to(&mut output);
        assert_eq!(output[SAMPLES - 2..], [0.25, -0.5]);
        b.add_to(&mut output);
        let pcm = pcm(&output);
        assert_eq!(pcm[SAMPLES - 2], (0.75 * i16::MAX as f32) as i16);
        assert_eq!(pcm[SAMPLES - 1], -i16::MAX);
        for _ in 0..RESERVE_BLOCKS {
            a.add_to(&mut [0.; SAMPLES]);
        }
        let mut next = [0.; SAMPLES];
        a.add_to(&mut next);
        assert_eq!(next, [0.; SAMPLES]);
    }
    #[test]
    fn queue_discards_old_audio_and_invalid_samples_stay_silent() {
        let mut buffer = Buffer::default();
        buffer.push(&bytes(0.5, -0.5, 480 * 10));
        buffer.push(&bytes(f32::NAN, f32::INFINITY, 480 * MAX_BLOCKS));
        assert_eq!(buffer.samples.len(), SAMPLES * MAX_BLOCKS);
        let mut output = [0.; SAMPLES];
        buffer.add_to(&mut output);
        assert_eq!(output, [0.; SAMPLES]);
    }

    #[test]
    fn delayed_packets_preserve_the_original_stereo_waveform() {
        let mut buffer = Buffer::default();
        let mut written = 0;
        let mut played = 0;
        let sample = |n: usize| (n as f32 * 0.05).sin() * 0.75;
        for tick in 0..90 {
            let packets = match tick % 15 {
                8 | 9 => 0,
                10 => 3,
                _ => 1,
            };
            let mut data = Vec::new();
            for _ in 0..packets * 480 {
                let left = sample(written);
                data.extend(left.to_le_bytes());
                data.extend((-left).to_le_bytes());
                written += 1;
            }
            buffer.push(&data);
            let mut out = [0.; SAMPLES];
            buffer.add_to(&mut out);
            if tick >= RESERVE_BLOCKS - 1 {
                for frame in out.chunks_exact(2) {
                    if played >= FADE_FRAMES {
                        assert_eq!(frame, [sample(played), -sample(played)]);
                    }
                    played += 1;
                }
            }
        }
    }

    #[test]
    fn short_isolated_sound_is_played_without_waiting_for_the_next_sound() {
        let mut buffer = Buffer::default();
        buffer.push(&bytes(0.5, -0.25, 200));
        for _ in 1..RESERVE_BLOCKS {
            let mut out = [0.; SAMPLES];
            buffer.add_to(&mut out);
            assert_eq!(out, [0.; SAMPLES]);
        }
        let mut out = [0.; SAMPLES];
        buffer.add_to(&mut out);
        assert_eq!(out[398..400], [0.5, -0.25]);
        assert!(out[400] < 0.5 && out[400] > 0.49);
        assert_eq!(out[SAMPLES - 2..], [0., 0.]);
    }

    #[test]
    fn application_packets_split_across_events_keep_every_stereo_frame_in_order() {
        let mut blocks = PcmBlocks::default();
        let mut result = Vec::new();
        let mut expected = Vec::new();
        for (index, frames) in [200, 700, 540, 480].into_iter().enumerate() {
            let level = (index + 1) as f32 * 0.125;
            let left = (level * i16::MAX as f32) as i16;
            expected.extend([left, -left].repeat(frames));
            blocks.push(&bytes(level, -level, frames), |block| {
                assert_eq!(block.len(), SAMPLES);
                result.extend(block);
            });
        }
        assert_eq!(result, expected);
        assert!(blocks.0.is_empty());
    }

    #[test]
    fn mixer_catches_up_after_a_late_wakeup_and_rebases_after_suspension() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let wakeup = start + ms(25);
        let first = next_tick(start, wakeup);
        assert_eq!(first, start + ms(10));
        let second = next_tick(first, wakeup);
        assert_eq!(next_tick(second, wakeup), start + ms(30));
        let resume = start + Duration::from_secs(60);
        assert_eq!(next_tick(second, resume), resume + ms(10));
    }
    fn process(pid: u32, parent: u32, echo: bool, allowed: bool) -> Process {
        Process {
            pid,
            parent,
            created_at: pid as u64,
            echo,
            allowed,
        }
    }
    #[test]
    fn excludes_call_clients_and_their_helpers_without_blocking_every_explorer_child() {
        let processes = [
            process(1, 0, false, false),
            process(2, 1, true, false),
            process(3, 2, false, true),
            process(4, 1, false, true),
            process(5, 4, false, true),
            process(6, 1, true, false),
            process(7, 6, false, true),
        ]
        .into_iter()
        .map(|p| (p.pid, p))
        .collect();
        assert_eq!(
            roots(&[1, 2, 3, 4, 5, 6, 7].into(), &processes),
            [(4, 4)].into()
        );
    }
    #[test]
    fn removes_broad_roots_when_a_call_client_appears_under_them() {
        let mut processes: BTreeMap<_, _> =
            [process(1, 0, false, true), process(2, 1, false, true)]
                .into_iter()
                .map(|p| (p.pid, p))
                .collect();
        assert_eq!(roots(&[1, 2].into(), &processes), [(1, 1)].into());
        processes.insert(3, process(3, 1, true, false));
        assert_eq!(roots(&[1, 2, 3].into(), &processes), [(2, 2)].into());
    }
    #[test]
    fn recycled_parent_and_cycles_do_not_capture_an_unrelated_tree() {
        let mut processes: BTreeMap<_, _> =
            [process(10, 20, false, true), process(20, 0, true, false)]
                .into_iter()
                .map(|p| (p.pid, p))
                .collect();
        assert_eq!(roots(&[10, 20].into(), &processes), [(10, 10)].into());
        processes.get_mut(&10).unwrap().created_at = 20;
        processes.get_mut(&20).unwrap().parent = 10;
        assert!(roots(&[10, 20].into(), &processes).is_empty());
    }
}
