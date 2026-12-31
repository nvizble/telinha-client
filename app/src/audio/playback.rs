//! A small playout reserve between WebRTC's 10 ms frames and the device clock.
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub(super) struct Input {
    pcm: Producer<i16>,
    channels: usize,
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
            channels,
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
    pub fn push(&mut self, samples: &[i16], source_channels: usize) {
        if !(1..=2).contains(&source_channels) || !samples.len().is_multiple_of(source_channels) {
            return;
        }
        if source_channels == self.channels {
            if self.pcm.push_entire_slice(samples).is_ok() {
                self.written += samples.len() as u64;
            } else {
                self.discard_queued();
            }
            return;
        }

        // One decoded frame must take one device frame, even on 5.1/7.1 outputs.
        // write_chunk zeroes the other channels. Both slices end on frame boundaries
        // because the ring capacity and every write are multiples of self.channels.
        let count = samples.len() / source_channels * self.channels;
        let Ok(mut chunk) = self.pcm.write_chunk(count) else {
            self.discard_queued();
            return;
        };
        let (head, tail) = chunk.as_mut_slices();
        let frames = head
            .chunks_exact_mut(self.channels)
            .chain(tail.chunks_exact_mut(self.channels));
        for (src, dst) in samples.chunks_exact(source_channels).zip(frames) {
            if self.channels == 1 {
                dst[0] = ((i32::from(src[0]) + i32::from(src[1])) / 2) as i16;
            } else {
                dst[0] = src[0];
                dst[1] = src[source_channels - 1];
            }
        }
        chunk.commit_all();
        self.written += count as u64;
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
                input.push(&block, 2);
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
            input.push(&[16384; 480], 1);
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
            input.push(&[-16384; 480], 1);
            output.render(&mut out, 1., |s| s);
            assert_eq!(out, [0.; 480]);
        }
        input.push(&[-16384; 480], 1);
        output.render(&mut out, 1., |s| s);
        assert!(out[0] > -0.01);
        assert_eq!(out[95], -0.5);
    }

    #[test]
    fn device_stall_and_fast_reselection_discard_only_stale_audio() {
        let (mut input, mut output) = buffer(44100, 2);
        input.push(&stereo(-10000, 20000, 8820), 2);
        input.push(&stereo(-10000, 20000, 441), 2); // Device stalled at the capacity limit.
        let mut out = [0.; 512];
        output.render(&mut out, 1., |s| s);
        assert_eq!(out, [0.; 512]);
        input.push(&stereo(-10000, 20000, 441), 2);
        input.discard_queued();
        input.push(&stereo(20000, -10000, 2205), 2);
        output.render(&mut out, 1., |s| s);
        assert!(out.chunks_exact(2).all(|f| f[0] > 0. && f[1] < 0.));
        output.render(&mut out, 0., |s| s);
        assert_eq!(out, [0.; 512]);
    }

    #[test]
    fn mono_and_stereo_keep_their_duration_on_surround_outputs() {
        for channels in [2, 6, 8] {
            let (mut input, mut output) = buffer(48000, channels);
            let mut out = vec![0.; 480 * usize::from(channels)];
            let stereo_block = stereo(16384, -8192, 480);
            for tick in 0..120 {
                if tick < 60 {
                    input.push(&[16384; 480], 1);
                } else {
                    input.push(&stereo_block, 2);
                }
                output.render(&mut out, 1., |s| s);
                if tick >= 4 {
                    // Three blocks stay queued after start. The switch must be sample-aligned.
                    let right = if tick < 63 { 0.5 } else { -0.25 };
                    for frame in out.chunks_exact(usize::from(channels)) {
                        assert_eq!(&frame[..2], &[0.5, right]);
                        assert!(frame[2..].iter().all(|&s| s == 0.));
                    }
                }
            }
        }
    }

    #[test]
    fn downmixes_to_mono_without_overflow_or_partial_frames() {
        let (mut input, mut output) = buffer(48000, 1);
        input.push(&[1000; 521], 2);
        input.push(&[1000; 480], 0);
        input.push(&stereo(30000, 20000, 1920), 2);
        let mut out = [0.; 480];
        output.render(&mut out, 1., |s| s);
        assert_eq!(out[95..], [25000. / 32768.; 385]);
    }
}
