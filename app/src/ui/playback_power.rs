//! Report freshly displayed fullscreen video to Windows without changing
//! the user's power plan or keeping an execution-state lock on the UI thread.
use crate::stream_selection::GALLERY_PAGE_SIZE;
use std::time::{Duration, Instant};

type Frames = [Option<usize>; GALLERY_PAGE_SIZE];

#[derive(Default)]
pub(super) struct Activity {
    checked: Option<Instant>,
    previous: Frames,
    #[cfg(target_os = "windows")]
    failed: bool,
}

impl Activity {
    // Sample at most once a second, independent of the stream's frame rate.
    pub(super) fn due(&mut self, now: Instant) -> bool {
        if self
            .checked
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
        {
            return false;
        }
        self.checked = Some(now);
        true
    }

    fn should_report(&mut self, frames: Frames, visible: bool, minimized: bool) -> bool {
        // GPUI assigns each newly decoded RenderImage its own ID. A redraw,
        // a frozen last frame or reordering the same tiles is not activity.
        let changed = frames
            .iter()
            .any(|id| id.is_some() && !self.previous.contains(id));
        self.previous = frames;
        changed && visible && !minimized
    }

    #[cfg(target_os = "windows")]
    pub(super) fn present(
        &mut self,
        window: &impl raw_window_handle::HasWindowHandle,
        frames: Frames,
    ) {
        use raw_window_handle::RawWindowHandle;
        use windows::Win32::{
            Foundation::HWND,
            System::Power::{ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
            UI::WindowsAndMessaging::{IsIconic, IsWindowVisible},
        };

        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(native) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(native.hwnd.get() as *mut _);
        // SAFETY: the GPUI window handle is borrowed for this call only. A
        // second monitor may be playing video without keyboard focus.
        let (visible, minimized) =
            unsafe { (IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool()) };
        if !self.should_report(frames, visible, minimized) {
            return;
        }
        // Without ES_CONTINUOUS this only resets the two idle timers. The
        // next moment playback stops, normal timeouts apply automatically,
        // even if the window closes without a final render.
        let previous = unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
        let failed = previous.0 == 0;
        if failed && !self.failed {
            tracing::warn!(
                event = "playback_power_failed",
                "Windows did not reset the video playback idle timers"
            );
        }
        self.failed = failed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_new_video_but_not_controls_or_stale_images() {
        let mut activity = Activity::default();
        assert!(!activity.should_report([None; GALLERY_PAGE_SIZE], true, false));
        let mut frames = [None; GALLERY_PAGE_SIZE];
        frames[0] = Some(0);
        assert!(activity.should_report(frames, true, false));
        assert!(!activity.should_report(frames, true, false));
        frames[0] = Some(1);
        assert!(activity.should_report(frames, true, false));
        assert!(!activity.should_report([None; GALLERY_PAGE_SIZE], true, false));
    }

    #[test]
    fn minimized_or_hidden_playback_stops_reporting_until_a_new_visible_frame() {
        let mut activity = Activity::default();
        let mut frames = [None; GALLERY_PAGE_SIZE];
        frames[0] = Some(1);
        assert!(activity.should_report(frames, true, false));
        frames[0] = Some(2);
        assert!(!activity.should_report(frames, true, true));
        frames[0] = Some(3);
        assert!(!activity.should_report(frames, false, false));
        assert!(!activity.should_report(frames, true, false));
        frames[0] = Some(4);
        assert!(activity.should_report(frames, true, false));
    }

    #[test]
    fn gallery_counts_any_playing_tile_but_not_reordering() {
        let mut activity = Activity::default();
        let mut frames = [Some(10), None, Some(12), Some(13)];
        assert!(activity.should_report(frames, true, false));
        frames.swap(0, 2);
        assert!(!activity.should_report(frames, true, false));
        frames[2] = None;
        assert!(!activity.should_report(frames, true, false));
        frames[3] = Some(14);
        assert!(activity.should_report(frames, true, false));
    }

    #[test]
    fn long_playback_keeps_reporting_at_most_once_per_second() {
        let mut activity = Activity::default();
        let start = Instant::now();
        for second in 0..3600 {
            let now = start + Duration::from_secs(second);
            assert!(activity.due(now));
            let mut frames = [None; GALLERY_PAGE_SIZE];
            frames[0] = Some(second as usize * 60);
            assert!(activity.should_report(frames, true, false));
            assert!(!activity.due(now + Duration::from_millis(999)));
        }
    }
}
