//! What makes the sound. It is told what to play and reports how that is going.
//! The queue and the library are not its concern.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use async_channel as async_chan;
use librespot::{
    core::{SpotifyId, SpotifyUri, audio_key::AudioKeyError, session::Session},
    metadata::audio::AudioItem,
    playback::{
        config::{PlayerConfig, VolumeCtrl},
        mixer::{self, Mixer, MixerConfig},
        player::{Player, PlayerEventChannel},
    },
};

use crate::audio::{self, NarrationClip};

/// Plays through librespot, which fetches and decodes the tracks itself over
/// the playback session. It cannot outlive that session, so the two are
/// opened and dropped together.
#[derive(Clone)]
pub struct LibrespotEngine {
    player: Arc<Player>,
    mixer: Arc<dyn Mixer>,
    session: Session,
    /// Lines waiting to be spoken. The output device only exists on the
    /// player's own thread, so everything audible reaches it this way.
    narration: async_chan::Sender<NarrationClip>,
    /// Raised when the listener interrupts, so a line still being handed
    /// to the device is dropped rather than played out first. Cleared by
    /// the next line, which is a fresh intent to speak.
    narration_interrupted: Arc<AtomicBool>,
    /// Raised before a load or a seek, so the sink does not log the silence
    /// they cause as a playback fault.
    silence_expected: Arc<AtomicBool>,
}

impl LibrespotEngine {
    /// Opens a player on `session`. The output device itself is opened later,
    /// on the player's own thread.
    pub(crate) fn start(session: Session) -> Result<Self> {
        let mixer = mixer::find(None).context("no supported audio mixer is available")?(
            MixerConfig::default(),
        )?;
        let volume = mixer.get_soft_volume();
        let player_config = PlayerConfig {
            position_update_interval: Some(Duration::from_millis(250)),
            ..PlayerConfig::default()
        };
        let (narration_sender, narration) = async_chan::unbounded();
        let sink_mixer = mixer.clone();
        let narration_interrupted = Arc::new(AtomicBool::new(false));
        let sink_interrupted = narration_interrupted.clone();
        let silence_expected = Arc::new(AtomicBool::new(false));
        let sink_silence_expected = silence_expected.clone();
        let player = Player::new(player_config, session.clone(), volume, move || {
            audio::open(
                narration.clone(),
                sink_mixer.get_soft_volume(),
                sink_interrupted.clone(),
                sink_silence_expected.clone(),
            )
        });
        Ok(Self {
            player,
            mixer,
            session,
            narration: narration_sender,
            narration_interrupted,
            silence_expected,
        })
    }

    pub fn load(&self, spotify_uri: SpotifyUri, playing: bool, position_ms: u32) {
        self.silence_expected.store(true, Ordering::Relaxed);
        self.player.load(spotify_uri, playing, position_ms);
    }

    pub fn play(&self) {
        // Carrying on lifts the silence a pause put on the DJ, so a line
        // queued just before it is still spoken.
        self.narration_interrupted.store(false, Ordering::Relaxed);
        self.player.play();
    }

    pub fn pause(&self) {
        self.silence_narration();
        self.player.pause();
    }

    pub fn seek(&self, position_ms: u32) {
        self.silence_narration();
        self.silence_expected.store(true, Ordering::Relaxed);
        self.player.seek(position_ms);
    }

    pub fn set_volume(&self, volume: f32) {
        self.mixer
            .set_volume((volume.clamp(0., 1.) * f32::from(VolumeCtrl::MAX_VOLUME)) as u16);
    }

    pub fn stop(&self) {
        self.silence_narration();
        self.player.stop();
    }

    pub fn events(&self) -> PlayerEventChannel {
        self.player.get_player_event_channel()
    }

    /// Asks Spotify for a track's key, only to learn whether it is refused. No
    /// answer, or no way to ask, does not count as a refusal.
    ///
    /// librespot 0.8 reports a refused key as an ordinary unavailable track,
    /// and only after it has downloaded the whole file. Replace this with its
    /// own event once a release has one (librespot#1799).
    pub(crate) async fn key_refused(&self, uri: SpotifyUri) -> bool {
        if !matches!(uri, SpotifyUri::Track { .. }) {
            return false;
        }
        let Ok(item) = AudioItem::get_file(&self.session, uri).await else {
            return false;
        };
        // A track blocked in this country, or one replaced by another
        // release, says nothing about the account.
        if item.availability.is_err() {
            return false;
        }
        let (Ok(track), Some(file)) = (
            SpotifyId::try_from(&item.track_id),
            item.files.values().next(),
        ) else {
            return false;
        };
        let answer = self.session.audio_key().request(track, *file).await;
        answer.is_err_and(|error| {
            matches!(
                error.error.downcast_ref::<AudioKeyError>(),
                Some(AudioKeyError::AesKey)
            )
        })
    }

    /// Hands a decoded line to the output device, which speaks it before
    /// the next song. Nothing waits on it: a line that cannot be queued is
    /// simply not spoken.
    pub(crate) fn speak(&self, clip: NarrationClip) {
        // A line to say clears whatever interrupted the one before it.
        self.narration_interrupted.store(false, Ordering::Relaxed);
        let _ = self.narration.try_send(clip);
    }

    /// Cuts a line short. The device is only ever a fraction of a second
    /// ahead while speaking, so the voice stops about as fast as the music
    /// does. Skipping is the caller that needs this: it moves the player
    /// without pausing or stopping it.
    pub(crate) fn silence_narration(&self) {
        self.narration_interrupted.store(true, Ordering::Relaxed);
    }
}
