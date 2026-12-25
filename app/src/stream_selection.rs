//! Keep the viewer's chosen publisher across temporary subscription changes.
use crate::session::{RemoteStream, VideoKind};
use livekit::track::VideoQuality;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

pub const GALLERY_PAGE_SIZE: usize = 4;

/// LiveKit can announce either half of a track replacement first. Remove
/// stale pixels immediately, but allow a brief gap before signaling a stop.
#[derive(Default)]
pub struct ScreenAlerts {
    pending: HashMap<String, (Instant, String)>,
}

impl ScreenAlerts {
    pub fn started(&mut self, screens: &[RemoteStream], owner: &str) -> bool {
        self.pending.remove(owner).is_none() && !screens.iter().any(|s| s.participant == owner)
    }

    pub fn remove(&mut self, screens: &mut Vec<RemoteStream>, id: &str, now: Instant) {
        let Some(index) = screens.iter().position(|s| s.id == id) else {
            return;
        };
        let removed = screens.remove(index);
        if !screens.iter().any(|s| s.participant == removed.participant) {
            self.pending
                .insert(removed.participant, (now, removed.title));
        }
    }

    pub fn finished(&mut self, now: Instant) -> Vec<String> {
        self.pending
            .extract_if(|_, (at, _)| now.duration_since(*at) >= Duration::from_secs(1))
            .map(|(_, (_, title))| title)
            .collect()
    }
}

pub fn page_range(page: usize, count: usize) -> std::ops::Range<usize> {
    let start = page.min(count.saturating_sub(1) / GALLERY_PAGE_SIZE) * GALLERY_PAGE_SIZE;
    start..count.min(start + GALLERY_PAGE_SIZE)
}

/// The same set of tracks can be a gallery or a spotlight with a sidebar.
/// Include the focus in equality so that switching layouts updates the SFU.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct WatchPlan {
    pub videos: Vec<String>,
    pub audio_owner: Option<String>,
    spotlight: Option<String>,
}

impl WatchPlan {
    pub fn new<'a>(videos: impl IntoIterator<Item = &'a str>, audio_owner: Option<String>) -> Self {
        let mut plan = Self {
            audio_owner,
            ..Self::default()
        };
        for id in videos {
            if !plan.contains(id) {
                plan.videos.push(id.to_owned());
                if plan.videos.len() == GALLERY_PAGE_SIZE {
                    break;
                }
            }
        }
        plan
    }

    pub fn with_spotlight<'a>(
        focus: Option<&'a str>,
        sidebar: impl IntoIterator<Item = &'a str>,
        audio_owner: Option<String>,
    ) -> Self {
        let mut plan = Self::new(focus.into_iter().chain(sidebar), audio_owner);
        plan.spotlight = focus.map(str::to_owned);
        plan
    }

    pub fn video_quality(&self, id: &str) -> Option<VideoQuality> {
        self.contains(id).then(|| {
            if self.spotlight.as_deref() == Some(id) {
                VideoQuality::High
            } else {
                VideoQuality::Low
            }
        })
    }

    pub fn contains(&self, id: &str) -> bool {
        self.videos.iter().any(|video| video == id)
    }
}

#[derive(Default)]
pub struct Selection {
    participant: Option<String>,
    track: Option<String>,
    kind: Option<VideoKind>,
    stopped: bool,
    dismissed: HashSet<String>,
}

impl Selection {
    pub fn track(&self) -> Option<&str> {
        self.track.as_deref()
    }

    pub fn participant(&self) -> Option<&str> {
        self.participant.as_deref()
    }

    pub fn choose(&mut self, stream: Option<&RemoteStream>) {
        self.stopped = false;
        if let Some(stream) = stream {
            self.dismissed.remove(&stream.participant);
        } else {
            self.dismissed.clear();
        }
        self.participant = stream.map(|s| s.participant.clone());
        self.track = stream.map(|s| s.id.clone());
        self.kind = stream.map(|s| s.kind);
    }

    pub fn stop(&mut self, stream: &RemoteStream) {
        self.dismissed.insert(stream.participant.clone());
        if self.participant.as_deref() == Some(&stream.participant) {
            self.track = None;
            self.participant = None;
            self.kind = None;
            self.stopped = true;
        }
    }

    pub fn dismissed(&self, stream: &RemoteStream) -> bool {
        self.dismissed.contains(&stream.participant)
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    pub fn clear_focus(&mut self) {
        self.participant = None;
        self.track = None;
        self.kind = None;
        self.stopped = false;
    }

    pub fn added(&mut self, stream: &RemoteStream) -> bool {
        if self.stopped
            || self.dismissed(stream)
            || stream.kind != self.kind.unwrap_or(VideoKind::Screen)
            || self.track.as_ref().is_some_and(|track| track != &stream.id)
            || self
                .participant
                .as_ref()
                .is_some_and(|participant| participant != &stream.participant)
        {
            return false;
        }
        let changed = self.track.as_deref() != Some(&stream.id);
        self.choose(Some(stream));
        changed
    }

    /// A replacement may be subscribed before the old track is removed. Recover
    /// only a unique track from the chosen owner/kind, never another broadcaster.
    pub fn recover<'a>(
        &mut self,
        streams: impl IntoIterator<Item = &'a RemoteStream>,
        removed: &str,
    ) {
        if self.track.is_some() || self.participant.is_none() {
            return;
        }
        let candidates: Vec<_> = streams
            .into_iter()
            .filter(|stream| {
                stream.id != removed
                    && self.participant.as_ref() == Some(&stream.participant)
                    && self.kind == Some(stream.kind)
            })
            .collect();
        if let [stream] = candidates.as_slice() {
            self.choose(Some(stream));
        }
    }

    pub fn removed(&mut self, track: &str) -> bool {
        if self.track.as_deref() != Some(track) {
            return false;
        }
        // Remember the owner even when the SDK removes all publications during
        // a full reconnect. Another publisher must never become the fallback.
        self.track = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(id: &str, participant: &str) -> RemoteStream {
        RemoteStream {
            id: id.into(),
            participant: participant.into(),
            title: "Same display name".into(),
            avatar_url: telinha_shared::Avatar::Invalid,
            kind: VideoKind::Screen,
        }
    }

    #[test]
    fn screen_replacement_does_not_announce_a_stop_or_another_start() {
        let mut alerts = ScreenAlerts::default();
        let mut screens = vec![screen("b", "bob")];
        let now = Instant::now();
        assert!(alerts.started(&screens, "alice"));
        screens.push(screen("a1", "alice"));
        // New publication before old removal.
        assert!(!alerts.started(&screens, "alice"));
        screens.push(screen("a2", "alice"));
        alerts.remove(&mut screens, "a1", now);
        assert!(alerts.finished(now + Duration::from_secs(2)).is_empty());
        // The SFU can also report a short gap between tracks.
        alerts.remove(&mut screens, "a2", now);
        assert!(alerts.finished(now + Duration::from_millis(500)).is_empty());
        assert!(!alerts.started(&screens, "alice"));
        screens.push(screen("a3", "alice"));
        assert!(alerts.finished(now + Duration::from_secs(2)).is_empty());
        // A real stop still fires, exactly once, independent of other owners.
        alerts.remove(&mut screens, "a3", now);
        assert!(alerts.started(&screens, "charlie"));
        assert_eq!(
            alerts.finished(now + Duration::from_secs(1)),
            ["Same display name"]
        );
        assert!(alerts.finished(now + Duration::from_secs(2)).is_empty());
    }

    #[test]
    fn stop_survives_republication_and_other_publishers_until_explicit_play() {
        let mut choice = Selection::default();
        let alice = screen("a", "alice");
        choice.added(&alice);
        choice.stop(&alice);
        assert!(choice.stopped());
        assert!(!choice.added(&screen("b", "bob")));
        let replacement = screen("a2", "alice");
        assert!(choice.dismissed(&replacement));
        assert!(!choice.added(&replacement));
        choice.choose(Some(&screen("b", "bob")));
        choice.stop(&replacement);
        assert_eq!(choice.track(), Some("b"));
        choice.choose(Some(&replacement));
        assert!(!choice.dismissed(&replacement));
        choice.stop(&replacement);
        choice.choose(None);
        assert!(choice.added(&alice));
    }

    #[test]
    fn changing_the_spotlight_preserves_a_closed_camera_until_reopened_or_leaving() {
        let mut focus = Selection::default();
        let mut camera = screen("cam", "alice");
        camera.kind = VideoKind::Camera;
        focus.choose(Some(&camera));
        focus.stop(&camera);
        focus.clear_focus();
        camera.id = "new-cam".into();
        assert!(focus.dismissed(&camera));
        focus.choose(Some(&camera));
        assert!(!focus.dismissed(&camera));
        focus.stop(&camera);
        focus.choose(None);
        assert!(!focus.dismissed(&camera));
    }

    #[test]
    fn focus_changes_quality_even_if_the_track_list_and_audio_are_unchanged() {
        let audio = Some("alice".to_owned());
        let gallery = WatchPlan::new(["screen", "camera"], audio.clone());
        let stage = WatchPlan::with_spotlight(Some("screen"), ["camera"], audio.clone());
        assert_eq!(gallery.videos, stage.videos);
        assert_ne!(gallery, stage);
        assert_eq!(gallery.video_quality("screen"), Some(VideoQuality::Low));
        assert_eq!(stage.video_quality("screen"), Some(VideoQuality::High));
        assert_eq!(stage.video_quality("camera"), Some(VideoQuality::Low));
        assert_eq!(stage.video_quality("other"), None);
        let camera = WatchPlan::with_spotlight(Some("camera"), ["camera", "other"], audio.clone());
        assert_eq!(camera.video_quality("camera"), Some(VideoQuality::High));
        assert_eq!(camera.video_quality("other"), Some(VideoQuality::Low));
        assert_eq!(camera.audio_owner, audio);
        let sidebar = WatchPlan::with_spotlight(None, ["camera"], None);
        assert_eq!(sidebar.video_quality("camera"), Some(VideoQuality::Low));
    }

    #[test]
    fn gallery_subscribes_only_to_the_current_page_and_clamps_when_publishers_leave() {
        let ids: Vec<_> = (0..19).map(|n| n.to_string()).collect();
        let mut visited = Vec::new();
        for page in 0..ids.len().div_ceil(GALLERY_PAGE_SIZE) {
            let visible = &ids[page_range(page, ids.len())];
            let plan = WatchPlan::new(visible.iter().map(String::as_str), None);
            assert_eq!(&plan.videos, visible);
            assert!(plan.videos.len() <= 4);
            visited.extend(plan.videos);
        }
        assert_eq!(visited, ids);
        assert_eq!(page_range(12, 5), 4..5);
        assert_eq!(page_range(12, 0), 0..0);
        assert_eq!(
            WatchPlan::new(["focus", "focus", "a", "b", "c", "d"], None).videos,
            ["focus", "a", "b", "c"]
        );
    }

    #[test]
    fn interleaved_reconnects_do_not_switch_to_another_publisher() {
        let mut selection = Selection::default();
        assert!(selection.added(&screen("a1", "alice")));
        assert!(!selection.added(&screen("b1", "bob")));
        assert!(selection.removed("a1"));
        assert!(!selection.added(&screen("b2", "bob")));
        assert_eq!(selection.track(), None);
        assert_eq!(selection.participant(), Some("alice"));
        assert!(selection.added(&screen("a2", "alice")));
        assert!(!selection.removed("a1"));
        assert_eq!(selection.track(), Some("a2"));
    }

    #[test]
    fn explicit_choice_wins_over_new_tracks_and_republished_cameras() {
        let mut selection = Selection::default();
        selection.added(&screen("a1", "alice"));
        selection.choose(Some(&screen("b1", "bob")));
        assert!(!selection.added(&screen("a2", "alice")));
        let mut camera = screen("camera-b", "bob");
        camera.kind = VideoKind::Camera;
        assert!(!selection.added(&camera));
        assert!(!selection.removed("a1"));
        assert_eq!(selection.track(), Some("b1"));
        assert!(selection.removed("b1"));
        assert!(!selection.added(&screen("c1", "charlie")));
        assert_eq!(selection.track(), None);
        selection.choose(Some(&screen("c1", "charlie")));
        assert!(!selection.added(&screen("b2", "bob")));
        assert_eq!(selection.track(), Some("c1"));
    }

    #[test]
    fn leaving_the_room_resets_the_choice_for_the_next_session() {
        let mut selection = Selection::default();
        selection.added(&screen("a1", "alice"));
        selection.choose(None);
        assert_eq!(selection.participant(), None);
        assert!(selection.added(&screen("b1", "bob")));
        assert_eq!(selection.track(), Some("b1"));
    }

    #[test]
    fn an_explicit_camera_focus_follows_only_that_person_and_media_kind() {
        let mut focused = Selection::default();
        let mut camera = screen("cam-a1", "alice");
        camera.kind = VideoKind::Camera;
        assert!(!focused.added(&camera));
        focused.choose(Some(&camera));
        assert!(focused.removed("cam-a1"));
        assert!(!focused.added(&screen("screen-a", "alice")));
        let mut other = camera.clone();
        other.id = "cam-b".into();
        other.participant = "bob".into();
        assert!(!focused.added(&other));
        assert_eq!(focused.track(), None);
        camera.id = "cam-a2".into();
        assert!(focused.added(&camera));
        assert_eq!(focused.track(), Some("cam-a2"));
        assert!(!focused.removed("cam-a1"));
        focused.choose(None);
        assert!(!focused.added(&camera));
    }

    #[test]
    fn an_overlapping_subscription_does_not_replace_a_live_choice() {
        let mut selection = Selection::default();
        selection.choose(Some(&screen("a1", "alice")));
        assert!(!selection.added(&screen("a2", "alice")));
        assert_eq!(selection.track(), Some("a1"));
        assert!(selection.removed("a1"));
        let streams = [
            screen("a1", "alice"),
            screen("b1", "bob"),
            screen("a2", "alice"),
        ];
        selection.recover(&streams, "a1");
        assert_eq!(selection.track(), Some("a2"));
        selection.choose(Some(&screen("b1", "bob")));
        selection.recover(&streams, "a2");
        assert_eq!(selection.track(), Some("b1"));
    }
}
