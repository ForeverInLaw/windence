//! What makes the sound. An engine is told what to play and reports how that
//! is going. The queue and the library are not its concern.

mod librespot;
mod soloist;

use std::sync::Arc;

use ::librespot::{
    core::SpotifyUri,
    playback::player::{PlayerEvent, PlayerEventChannel},
};
use anyhow::Result;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::{audio::NarrationClip, playback::PlaybackSession};

pub use self::librespot::LibrespotEngine;
use self::soloist::Account;
pub use self::soloist::{
    CodeRequest, Installation as SoloistInstallation, SignIn as SoloistSignIn, SoloistEngine,
    valid_key as valid_soloist_key,
};

/// How a track is going. Every event names its track, so one that arrives
/// after the queue has moved on can be told apart.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    Loading {
        uri: String,
    },
    Playing {
        uri: String,
        position_ms: u32,
    },
    /// Music came back without Windence asking, from another device.
    Resumed {
        uri: String,
        position_ms: u32,
    },
    Paused {
        uri: String,
        position_ms: u32,
    },
    Position {
        uri: String,
        position_ms: u32,
    },
    Ended {
        uri: String,
    },
    /// This track cannot be played; the next one may be.
    Unavailable {
        uri: String,
    },
    /// The engine cannot go on, whatever the track. `reason` is shown.
    Failed {
        uri: String,
        position_ms: u32,
        reason: String,
    },
}

impl EngineEvent {
    fn from_player(event: PlayerEvent) -> Option<Self> {
        Some(match event {
            PlayerEvent::Loading { track_id, .. } => Self::Loading {
                uri: track_id.to_string(),
            },
            PlayerEvent::Playing {
                track_id,
                position_ms,
                ..
            } => Self::Playing {
                uri: track_id.to_string(),
                position_ms,
            },
            PlayerEvent::Paused {
                track_id,
                position_ms,
                ..
            } => Self::Paused {
                uri: track_id.to_string(),
                position_ms,
            },
            PlayerEvent::PositionChanged {
                track_id,
                position_ms,
                ..
            }
            | PlayerEvent::PositionCorrection {
                track_id,
                position_ms,
                ..
            }
            | PlayerEvent::Seeked {
                track_id,
                position_ms,
                ..
            } => Self::Position {
                uri: track_id.to_string(),
                position_ms,
            },
            PlayerEvent::EndOfTrack { track_id, .. } => Self::Ended {
                uri: track_id.to_string(),
            },
            PlayerEvent::Unavailable { track_id, .. } => Self::Unavailable {
                uri: track_id.to_string(),
            },
            _ => return None,
        })
    }
}

/// The reports of one engine, from the moment they were asked for.
pub enum EngineEvents {
    Librespot(PlayerEventChannel),
    Soloist(UnboundedReceiver<EngineEvent>),
}

impl EngineEvents {
    /// The next report, or `None` once the engine is gone.
    pub async fn recv(&mut self) -> Option<EngineEvent> {
        match self {
            Self::Librespot(events) => loop {
                if let Some(event) = EngineEvent::from_player(events.recv().await?) {
                    return Some(event);
                }
            },
            Self::Soloist(events) => events.recv().await,
        }
    }
}

#[derive(Clone)]
pub enum Engine {
    Librespot(LibrespotEngine),
    Soloist(SoloistEngine),
}

impl Engine {
    /// Plays through `soloist` if it is given, and through librespot if not.
    pub(crate) fn start(
        session: &PlaybackSession,
        soloist: Option<SoloistInstallation>,
    ) -> Result<Self> {
        if let Some(soloist) = soloist {
            log::info!("playback: playing through Soloist");
            return Ok(Self::Soloist(SoloistEngine::start(
                soloist,
                Account {
                    name: session.account_id(),
                    code: Arc::new(|request| Box::pin(PlaybackSession::soloist_code(request))),
                },
            )));
        }
        LibrespotEngine::start(session.librespot()).map(Self::Librespot)
    }

    /// Whether the music goes on when the Spotify session is lost.
    pub fn outlives_session(&self) -> bool {
        matches!(self, Self::Soloist(_))
    }

    /// The player to measure listens on, and to report playback for. Soloist
    /// is a Spotify client of its own and tells Spotify what it plays.
    pub fn reported_by_us(&self) -> Option<&LibrespotEngine> {
        match self {
            Self::Librespot(engine) => Some(engine),
            Self::Soloist(_) => None,
        }
    }

    pub(crate) fn soloist(&self) -> Option<&SoloistEngine> {
        match self {
            Self::Librespot(_) => None,
            Self::Soloist(engine) => Some(engine),
        }
    }

    /// Whether the DJ's lines can be spoken. Soloist takes tracks only.
    pub fn can_narrate(&self) -> bool {
        matches!(self, Self::Librespot(_))
    }

    pub fn load(&self, spotify_uri: SpotifyUri, playing: bool, position_ms: u32) {
        match self {
            Self::Librespot(engine) => engine.load(spotify_uri, playing, position_ms),
            Self::Soloist(engine) => engine.load(spotify_uri.to_string(), playing, position_ms),
        }
    }

    pub fn play(&self) {
        match self {
            Self::Librespot(engine) => engine.play(),
            Self::Soloist(engine) => engine.play(),
        }
    }

    pub fn pause(&self) {
        match self {
            Self::Librespot(engine) => engine.pause(),
            Self::Soloist(engine) => engine.pause(),
        }
    }

    pub fn seek(&self, position_ms: u32) {
        match self {
            Self::Librespot(engine) => engine.seek(position_ms),
            Self::Soloist(engine) => engine.seek(position_ms),
        }
    }

    pub fn set_volume(&self, volume: f32) {
        match self {
            Self::Librespot(engine) => engine.set_volume(volume),
            Self::Soloist(engine) => engine.set_volume(volume),
        }
    }

    pub fn stop(&self) {
        match self {
            Self::Librespot(engine) => engine.stop(),
            Self::Soloist(engine) => engine.stop(),
        }
    }

    /// Stops after a failure that the next track would share. Soloist
    /// remembers a track it could not start, even once the cause is gone, so
    /// it begins afresh with the next one.
    pub fn give_up(&self) {
        match self {
            Self::Librespot(engine) => engine.stop(),
            Self::Soloist(engine) => engine.give_up(),
        }
    }

    pub fn events(&self) -> EngineEvents {
        match self {
            Self::Librespot(engine) => EngineEvents::Librespot(engine.events()),
            Self::Soloist(engine) => EngineEvents::Soloist(engine.events()),
        }
    }

    /// Whether Spotify refuses this account the key for a track. Soloist
    /// fetches its own keys and reports its own failures.
    pub(crate) async fn key_refused(&self, uri: &str) -> bool {
        match (self, SpotifyUri::from_uri(uri)) {
            (Self::Librespot(engine), Ok(uri)) => engine.key_refused(uri).await,
            _ => false,
        }
    }

    pub(crate) fn speak(&self, clip: NarrationClip) {
        if let Self::Librespot(engine) = self {
            engine.speak(clip);
        }
    }

    pub(crate) fn silence_narration(&self) {
        if let Self::Librespot(engine) = self {
            engine.silence_narration();
        }
    }
}
