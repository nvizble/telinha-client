//! The encoder and the viewer share a single thumbnail budget. LiveKit scales
//! by the short side of a preset, so fit the actual source aspect ratio first.
use livekit::{
    options::{TrackPublishOptions, VideoCodec, VideoEncoding, VideoPreset},
    track::TrackSource,
    webrtc::video_source::VideoResolution,
};
use telinha_shared::Quality;

pub(crate) const SCREEN_PREVIEW: (u32, u32, u32) = (640, 360, 10);
const PREVIEW_BITRATE: u64 = 400_000;

fn default_codec() -> VideoCodec {
    // H.264 on macOS uses VideoToolbox. VP8 is the default elsewhere.
    if cfg!(target_os = "macos") {
        VideoCodec::H264
    } else {
        VideoCodec::VP8
    }
}

pub(crate) fn screen_options(quality: Quality, size: VideoResolution) -> TrackPublishOptions {
    let codec = match std::env::var("TELINHA_CODEC").as_deref() {
        Ok("h264") => VideoCodec::H264,
        Ok("vp8") => VideoCodec::VP8,
        Ok("vp9") => VideoCodec::VP9,
        Ok("av1") => VideoCodec::AV1,
        _ => default_codec(),
    };
    options(
        TrackSource::Screenshare,
        size,
        codec,
        quality.bitrate(),
        quality.fps(),
    )
}

pub(crate) fn camera_options(size: VideoResolution) -> TrackPublishOptions {
    options(TrackSource::Camera, size, default_codec(), 1_200_000, 30)
}

fn options(
    source: TrackSource,
    size: VideoResolution,
    codec: VideoCodec,
    bitrate: u64,
    fps: u32,
) -> TrackPublishOptions {
    let (max_w, max_h, preview_fps) = if source == TrackSource::Camera {
        (640, 480, 15)
    } else {
        SCREEN_PREVIEW
    };
    let (w, h) = crate::camera::fit(size.width, size.height, max_w, max_h);
    // Don't duplicate small sources. The experimental VP9/AV1 overrides
    // use single-stream encoding, without VP8/H.264 simulcast RIDs.
    let simulcast = matches!(codec, VideoCodec::VP8 | VideoCodec::H264)
        && size.width.max(size.height) >= 480
        && w.min(h) < size.width.min(size.height);
    // Reserve the thumbnail's share of the room's 8 Mbps screen budget.
    let max_bitrate = if simulcast {
        bitrate.min(Quality::QuadHd30.bitrate() - PREVIEW_BITRATE)
    } else {
        bitrate
    };
    TrackPublishOptions {
        source,
        video_codec: codec,
        video_encoding: Some(VideoEncoding {
            max_bitrate,
            max_framerate: f64::from(fps),
        }),
        simulcast,
        simulcast_layers: simulcast.then(|| {
            vec![VideoPreset::new(
                w,
                h,
                PREVIEW_BITRATE,
                f64::from(preview_fps),
            )]
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit::options::{compute_video_encodings, video_layers_from_encodings};

    #[test]
    fn screen_sender_limits_follow_the_selected_ceiling_in_both_directions() {
        for (quality, bitrate, fps) in [
            (Quality::FullHd30, 4_000_000, 30.),
            (Quality::FullHd60, 6_000_000, 60.),
            (Quality::Hd60, 3_000_000, 60.),
            (Quality::FullHd30, 4_000_000, 30.),
        ] {
            let (width, height) = quality.dimensions();
            let options = screen_options(quality, VideoResolution { width, height });
            assert_eq!(options.source, TrackSource::Screenshare);
            let encodings = compute_video_encodings(width, height, &options);
            let main = &encodings[0];
            assert_eq!(main.max_bitrate, Some(bitrate));
            assert_eq!(main.max_framerate, Some(fps));
            assert_eq!(main.scale_resolution_down_by, Some(1.));
        }
    }

    #[test]
    fn quad_hd_keeps_both_layers_within_eight_megabits() {
        let size = VideoResolution {
            width: 2560,
            height: 1440,
        };
        for codec in [VideoCodec::H264, VideoCodec::VP8, VideoCodec::VP9] {
            let settings = options(TrackSource::Screenshare, size.clone(), codec, 8_000_000, 30);
            let encodings = compute_video_encodings(size.width, size.height, &settings);
            assert_eq!(
                encodings.iter().filter_map(|e| e.max_bitrate).sum::<u64>(),
                8_000_000
            );
            assert_eq!(encodings[0].max_framerate, Some(30.));
        }
    }

    #[test]
    fn simulcast_has_one_bounded_thumbnail_and_one_full_size_layer() {
        for (width, height) in [(1920, 1080), (2224, 930), (2714, 762), (606, 1080)] {
            for codec in [VideoCodec::H264, VideoCodec::VP8] {
                let options = options(
                    TrackSource::Screenshare,
                    VideoResolution { width, height },
                    codec,
                    6_000_000,
                    60,
                );
                let encodings = compute_video_encodings(width, height, &options);
                let layers = video_layers_from_encodings(width, height, &encodings);
                assert_eq!(layers.len(), 2);
                assert_eq!((layers[0].width, layers[0].height), (width, height));
                assert!(layers[1].width <= 640 && layers[1].height <= 360);
                assert_eq!(layers[1].bitrate, 400_000);
                assert_eq!(encodings[1].rid, "q");
                assert_eq!(encodings[1].max_framerate, Some(10.));
            }
        }
        let camera = camera_options(VideoResolution {
            width: 1280,
            height: 720,
        });
        let encodings = compute_video_encodings(1280, 720, &camera);
        assert_eq!(encodings.len(), 2);
        assert_eq!(encodings[1].scale_resolution_down_by, Some(2.));
        assert_eq!(encodings[1].max_framerate, Some(15.));
    }

    #[test]
    fn small_sources_and_alternate_codecs_stay_single_layer() {
        for (width, height, codec) in [
            (640, 360, VideoCodec::VP8),
            (320, 180, VideoCodec::H264),
            (1920, 1080, VideoCodec::AV1),
            (1920, 1080, VideoCodec::VP9),
        ] {
            let options = options(
                TrackSource::Screenshare,
                VideoResolution { width, height },
                codec,
                4_000_000,
                30,
            );
            assert!(!options.simulcast);
            assert!(options.simulcast_layers.is_none());
            assert_eq!(compute_video_encodings(width, height, &options).len(), 1);
        }
    }
}
