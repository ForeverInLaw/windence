//! The messages of Soloist's local WebSocket API that Windence uses.
//! <https://developer.spotify.com/personal/documentation/soloist/reference/websocket-api>

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub(super) enum Command {
    Activate,
    GetState,
    /// Starts `uri`, or carries on with what is loaded.
    Play {
        #[serde(skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
    Pause,
    Seek {
        position_ms: u32,
    },
    /// From 0 to 100.
    SetVolume {
        volume: u8,
    },
    SetShuffle {
        enabled: bool,
    },
    SetRepeatContext {
        enabled: bool,
    },
    SetRepeatTrack {
        enabled: bool,
    },
}

impl Command {
    pub(super) fn to_json(&self) -> String {
        #[derive(Serialize)]
        struct Frame<'a> {
            r#type: &'static str,
            #[serde(flatten)]
            command: &'a Command,
        }
        serde_json::to_string(&Frame {
            r#type: "command",
            command: self,
        })
        .expect("a command is plain data")
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Message {
    AuthState {
        logged_in: bool,
        #[serde(default)]
        is_active: bool,
    },
    PlaybackState {
        status: Status,
        item: Option<Item>,
        position: Option<Position>,
    },
    TrackChanged {
        item: Option<Item>,
    },
    PlaybackChanged {
        status: Status,
    },
    PositionSync {
        position: Position,
    },
    /// The command was passed on, not that it has taken effect.
    CommandResult {
        command: String,
    },
    Error {
        message: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Playing,
    Paused,
    Buffering,
    #[default]
    #[serde(other)]
    Idle,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Item {
    #[serde(default)]
    pub uri: String,
    #[serde(default)]
    decorations: Decorations,
}

impl Item {
    /// The track's length, if Soloist gave one.
    pub(super) fn duration_ms(&self) -> Option<u32> {
        let length = self.decorations.playback.as_ref()?.duration_ms?;
        (length > 0.).then_some(length as u32)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Decorations {
    playback: Option<PlaybackDecoration>,
}

#[derive(Clone, Debug, Deserialize)]
struct PlaybackDecoration {
    duration_ms: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Position {
    position_ms: f64,
}

impl Position {
    pub(super) fn ms(&self) -> u32 {
        self.position_ms as u32
    }
}
