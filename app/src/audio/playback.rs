//! A small playout reserve between WebRTC's 10 ms frames and the device clock.
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub(super) struct Input {
    pcm: Producer<i16>,
    written: u64,
    discard_before: Arc<AtomicU64>,
}

pub(super) struct Output {
    pcm: Consumer<i16>,
    read: u64,
    discard_before: Arc<AtomicU64>,
    channels: usize,
    reserve: usize,
    capacity: usize,
    playing: bool,
    fade_frames: usize,
    attack: usize,
    release: usize,
    last: Vec<f32>,
}

pub(super) fn buffer(rate: u32, channels: u16) -> (Input, Output) {
    let channels = usize::from(channels);
    let rate = rate as usize;
    let capacity = (rate / 5).max(1) * channels; // At most 200 ms of decoded audio.
    let (producer, consumer) = RingBuffer::new(capacity);
    let discard_before = Arc::new(AtomicU64::new(0));
    (
        Input {
            pcm: producer,
            written: 0,
            discard_before: discard_before.clone(),
        },
        Output {
            pcm: consumer,
            read: 0,
            discard_before,
            channels,
            reserve: (rate * 30 / 1000) * channels,
            capacity,
            playing: false,
            fade_frames: (rate * 2 / 1000).max(1),
            attack: 0,
            release: 0,
            last: vec![0.; channels],
        },
    )
}

impl Input {
    pub fn push(&mut self, samples: &[i16]) {
        // A decoded frame always contains whole interleaved channel frames.
        if self.pcm.push_entire_slice(samples).is_ok() {
            self.written += samples.len() as u64;
        } else {
            // A stalled device should rejoin live audio when it resumes.
            self.discard_queued();
        }
    }

    pub fn discard_queued(&self) {
        // A rapid deselect/reselect can happen between two device callbacks.
        // Discard only the old samples, even if new audio has already arrived.
        self.discard_before.store(self.written, Ordering::Release);
    }
}

impl Output {
    pub fn render<T: Copy>(&mut self, out: &mut [T], gain: f32, convert: impl Fn(f32) -> T) {
        out.fill(convert(0.));
        let discard = self
            .discard_before
            .load(Ordering::Acquire)
            .saturating_sub(self.read) as usize;
        if discard > 0 {
            self.pcm.read_chunk(discard).unwrap().commit_all();
            self.read += discard as u64;
            self.playing = false;
            self.attack = 0;
            self.release = 0;
        }
        let needed = out.len() / self.channels * self.channels;
        let available = self.pcm.slots();
        if !self.playing && available >= (needed + self.reserve).min(self.capacity) {
            self.playing = true;
        }
        let count = if self.playing {
            needed.min(available)
        } else {
            0
        };
        if count > 0 {
            let mut samples = self.pcm.read_chunk(count).unwrap().into_iter();
            for frame in out[..count].chunks_exact_mut(self.channels) {
                self.attack = (self.attack + 1).min(self.fade_frames);
                let envelope = self.attack as f32 / self.fade_frames as f32;
                for (dst, last) in frame.iter_mut().zip(&mut self.last) {
                    *last = f32::from(samples.next().unwrap()) / 32768. * envelope;
                    *dst = convert(*last * gain);
                }
            }
            self.read += count as u64;
            self.release = self.fade_frames;
        }
        if count < needed {
            self.playing = false;
            self.attack = 0;
            for frame in out[count..needed]
                .chunks_exact_mut(self.channels)
                .take(self.release)
            {
                self.release -= 1;
                let envelope = self.release as f32 / self.fade_frames as f32;
                for (dst, last) in frame.iter_mut().zip(&self.last) {
                    *dst = convert(last * envelope * gain);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo(left: i16, right: i16, frames: usize) -> Vec<i16> {
        [left, right].repeat(frames)
    }

    #[test]
    fn tolerates_batched_delivery_without_silent_holes_or_channel_swaps() {
        let (mut input, mut output) = buffer(48000, 2);
        let block = stereo(16000, -8000, 480);
        let mut rendered = [0.; 960];
        for tick in 0..80 {
            let packets = match tick % 12 {
                6 | 7 => 0,
                8 => 3,
                _ => 1,
            };
            for _ in 0..packets {
                input.push(&block);
            }
            output.render(&mut rendered, 0.5, |s| s);
            if tick >= 4 {
                for frame in rendered.chunks_exact(2) {
                    assert_eq!(frame, [8000. / 32768., -4000. / 32768.]);
                }
            }
        }
    }

    #[test]
    fn real_underrun_fades_out_then_reprimes_and_fades_in() {
        let (mut input, mut output) = buffer(48000, 1);
        let mut out = [0.; 480];
        for _ in 0..4 {
            input.push(&[16384; 480]);
        }
        for _ in 0..4 {
            output.render(&mut out, 1., |s| s);
        }
        assert_eq!(out[479], 0.5);
        output.render(&mut out, 1., |s| s);
        assert!(out[0] > 0.49 && out[0] < 0.5);
        assert!(out.windows(2).all(|pair| pair[0] >= pair[1]));
        assert_eq!(out[95..], [0.; 385]);
        for _ in 0..3 {
            input.push(&[-16384; 480]);
            output.render(&mut out, 1., |s| s);
            assert_eq!(out, [0.; 480]);
        }
        input.push(&[-16384; 480]);
        output.render(&mut out, 1., |s| s);
        assert!(out[0] > -0.01);
        assert_eq!(out[95], -0.5);
    }

    #[test]
    fn device_stall_and_fast_reselection_discard_only_stale_audio() {
        let (mut input, mut output) = buffer(44100, 2);
        input.push(&stereo(-10000, 20000, 8820));
        input.push(&stereo(-10000, 20000, 441)); // Device stalled at the capacity limit.
        let mut out = [0.; 512];
        output.render(&mut out, 1., |s| s);
        assert_eq!(out, [0.; 512]);
        input.push(&stereo(-10000, 20000, 441));
        input.discard_queued();
        input.push(&stereo(20000, -10000, 2205));
        output.render(&mut out, 1., |s| s);
        assert!(out.chunks_exact(2).all(|f| f[0] > 0. && f[1] < 0.));
        output.render(&mut out, 0., |s| s);
        assert_eq!(out, [0.; 512]);
    }
}
