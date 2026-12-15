//! A stream's status (`playing` or `idle`), as the C++ snapserver reports it.
//!
//! C++ (`AsioStream`, `idle_threshold`): a stream is `playing` while it gets
//! audio that isn't silent; after `idle_threshold` (default 100 ms) of silence,
//! or of no audio at all, it is `idle`. Controllers show it (Snapweb's play icon),
//! and every change is a `Stream.OnUpdate` notification.
//!
//! Embedders feed audio ahead of time (with server timestamps), often in bursts,
//! so "no audio" is measured against the timestamps, not the arrival times: a
//! stream turns idle once the last audio that wasn't silent has played out, plus
//! the threshold.

use std::sync::Arc;

use tokio::sync::{Mutex, mpsc};

use crate::state::ServerState;
use crate::{AudioData, ServerEvent};

/// How long silence or a gap lasts before a stream is `idle` (C++'s default
/// `idle_threshold`).
pub(crate) const IDLE_THRESHOLD_USEC: i64 = 100_000;

/// A stream's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    /// No audio, or silence, for the threshold.
    Idle,
    /// Audio that isn't silent.
    Playing,
}

impl Status {
    /// The name in the control API.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Playing => "playing",
        }
    }
}

/// Decides a stream's status from the audio it gets.
#[derive(Debug)]
pub(crate) struct StatusTracker {
    status: Status,
    /// Silence in a row, in µs (at most the threshold).
    silence_usec: i64,
    /// While playing: the server time at which, without more audio that isn't
    /// silent, the stream is idle.
    idle_at_usec: Option<i64>,
}

impl StatusTracker {
    /// A stream starts idle.
    pub(crate) fn new() -> Self {
        Self {
            status: Status::Idle,
            silence_usec: 0,
            idle_at_usec: None,
        }
    }

    /// A frame of `duration_usec` from `timestamp_usec` (server time). Returns
    /// the new status if it changed.
    pub(crate) fn on_frame(
        &mut self,
        silent: bool,
        timestamp_usec: i64,
        duration_usec: i64,
    ) -> Option<Status> {
        if silent {
            self.silence_usec = (self.silence_usec + duration_usec).min(IDLE_THRESHOLD_USEC);
            if self.silence_usec >= IDLE_THRESHOLD_USEC {
                return self.set(Status::Idle);
            }
            return None;
        }
        self.silence_usec = 0;
        self.idle_at_usec = Some(timestamp_usec + duration_usec + IDLE_THRESHOLD_USEC);
        self.set(Status::Playing)
    }

    /// When to call [`Self::on_deadline`] (server time), if playing.
    pub(crate) fn deadline_usec(&self) -> Option<i64> {
        self.idle_at_usec
    }

    /// The deadline passed without audio that isn't silent: idle.
    pub(crate) fn on_deadline(&mut self) -> Option<Status> {
        self.set(Status::Idle)
    }

    fn set(&mut self, status: Status) -> Option<Status> {
        if status == Status::Idle {
            self.idle_at_usec = None;
        }
        if status == self.status {
            return None;
        }
        self.status = status;
        Some(status)
    }
}

/// Whether `data` is digital silence (all samples zero, as C++'s `isSilent`).
pub(crate) fn is_silent(data: &AudioData) -> bool {
    match data {
        AudioData::F32(samples) => samples.iter().all(|s| *s == 0.0),
        AudioData::Pcm(bytes) => bytes.iter().all(|b| *b == 0),
    }
}

/// The duration of `data` in µs.
pub(crate) fn duration_usec(data: &AudioData, rate: u32, channels: u16, frame_size: u16) -> i64 {
    let frames = match data {
        AudioData::F32(samples) => samples.len() / usize::from(channels.max(1)),
        AudioData::Pcm(bytes) => bytes.len() / usize::from(frame_size.max(1)),
    };
    (frames as i64 * 1_000_000) / i64::from(rate.max(1))
}

/// Publishes a stream's status: into the server state (`Server.GetStatus`) and as
/// [`ServerEvent::StreamStatus`] (`Stream.OnUpdate`).
#[derive(Clone)]
pub(crate) struct StatusReporter {
    pub(crate) stream_id: String,
    pub(crate) state: Arc<Mutex<ServerState>>,
    pub(crate) event_tx: mpsc::Sender<ServerEvent>,
}

impl StatusReporter {
    pub(crate) async fn report(&self, status: Status) {
        {
            let mut state = self.state.lock().await;
            if let Some(stream) = state.streams.iter_mut().find(|s| s.id == self.stream_id) {
                stream.status = status.as_str().into();
            }
        }
        tracing::debug!(stream = %self.stream_id, status = status.as_str(), "Stream status");
        let _ = self.event_tx.try_send(ServerEvent::StreamStatus {
            stream_id: self.stream_id.clone(),
            status: status.as_str().into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1000;

    #[test]
    fn audio_plays_and_silence_idles_after_the_threshold() {
        let mut t = StatusTracker::new();
        assert_eq!(t.on_frame(false, 0, 20 * MS), Some(Status::Playing));
        assert_eq!(t.on_frame(false, 20 * MS, 20 * MS), None);
        // 80 ms of silence: still playing; 100 ms: idle.
        for i in 0..4 {
            assert_eq!(t.on_frame(true, (40 + 20 * i) * MS, 20 * MS), None);
        }
        assert_eq!(t.on_frame(true, 120 * MS, 20 * MS), Some(Status::Idle));
        assert_eq!(t.deadline_usec(), None);
        assert_eq!(t.on_frame(true, 140 * MS, 20 * MS), None);
        assert_eq!(t.on_frame(false, 160 * MS, 20 * MS), Some(Status::Playing));
    }

    #[test]
    fn no_audio_idles_after_the_last_audio_played_out() {
        let mut t = StatusTracker::new();
        // Sent ahead: the frame plays from 200 ms.
        t.on_frame(false, 200 * MS, 20 * MS);
        assert_eq!(t.deadline_usec(), Some(320 * MS));
        assert_eq!(t.on_deadline(), Some(Status::Idle));
        assert_eq!(t.on_deadline(), None);
    }

    #[test]
    fn silence_is_all_zero() {
        assert!(is_silent(&AudioData::Pcm(vec![0; 8])));
        assert!(!is_silent(&AudioData::Pcm(vec![0, 0, 1, 0])));
        assert!(is_silent(&AudioData::F32(vec![0.0; 4])));
        assert!(!is_silent(&AudioData::F32(vec![0.0, 0.1])));
    }

    #[test]
    fn durations() {
        // 48 kHz, 16 bit stereo: 4 bytes a frame; 960 frames = 20 ms.
        assert_eq!(
            duration_usec(&AudioData::Pcm(vec![0; 3840]), 48000, 2, 4),
            20 * MS
        );
        assert_eq!(
            duration_usec(&AudioData::F32(vec![0.0; 1920]), 48000, 2, 8),
            20 * MS
        );
    }
}
