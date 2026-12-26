//! The message order here is the one Soloist 2.1.1 sent on Windows in the
//! first hand test, shortened to what the deck reads.

use std::time::{Duration, Instant};

use futures::{SinkExt as _, StreamExt as _};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message as Frame};

use super::{
    EngineEvent, SoloistEngine, Source,
    deck::{Deck, Step},
    protocol::Command,
};

const ONE: &str = "spotify:track:one";
const TWO: &str = "spotify:track:two";
const LENGTH_MS: u32 = 200_000;

/// A deck with a clock that only moves when told to.
struct Player {
    deck: Deck,
    now: Instant,
}

impl Player {
    fn paired() -> Self {
        let mut player = Self {
            deck: Deck::default(),
            now: Instant::now(),
        };
        player.hears(json!({"type": "auth_state", "logged_in": true, "is_active": true}));
        player
    }

    /// Paired, with `ONE` playing from the start.
    fn playing() -> Self {
        let mut player = Self::paired();
        player.load(ONE, 0);
        player.track_starts(ONE);
        player.steps();
        player
    }

    fn load(&mut self, uri: &str, position_ms: u32) {
        self.deck.load(uri.to_owned(), true, position_ms, self.now);
    }

    fn hears(&mut self, message: serde_json::Value) {
        let message = serde_json::from_value(message).unwrap();
        self.deck.receive(message, self.now);
    }

    fn confirms_play(&mut self) {
        self.hears(json!({"type": "command_result", "command": "play"}));
    }

    fn changes_to(&mut self, uri: &str) {
        self.hears(json!({"type": "track_changed", "item": item(uri)}));
    }

    fn status(&mut self, status: &str) {
        self.hears(json!({"type": "playback_changed", "status": status}));
    }

    fn at(&mut self, position_ms: u32) {
        self.hears(json!({"type": "position_sync", "position": {"position_ms": position_ms}}));
    }

    fn track_starts(&mut self, uri: &str) {
        self.confirms_play();
        self.changes_to(uri);
        self.status("buffering");
        self.at(0);
        self.status("playing");
        self.at(2);
    }

    fn wait(&mut self, time: Duration) {
        self.now += time;
        self.deck.tick(self.now);
    }

    fn steps(&mut self) -> Vec<Step> {
        self.deck.take_steps()
    }

    fn reports(&mut self) -> Vec<EngineEvent> {
        self.steps()
            .into_iter()
            .filter_map(|step| match step {
                Step::Report(event) => Some(event),
                _ => None,
            })
            .collect()
    }

    /// What was reported other than positions.
    fn changes(&mut self) -> Vec<EngineEvent> {
        let mut reports = self.reports();
        reports.retain(|event| !matches!(event, EngineEvent::Position { .. }));
        reports
    }
}

fn item(uri: &str) -> serde_json::Value {
    json!({"uri": uri, "decorations": {"playback": {"duration_ms": LENGTH_MS}}})
}

fn playing(uri: &str, position_ms: u32) -> EngineEvent {
    EngineEvent::Playing {
        uri: uri.into(),
        position_ms,
    }
}

fn paused(uri: &str, position_ms: u32) -> EngineEvent {
    EngineEvent::Paused {
        uri: uri.into(),
        position_ms,
    }
}

fn ended(uri: &str) -> EngineEvent {
    EngineEvent::Ended { uri: uri.into() }
}

#[test]
fn commands_have_the_documented_shape() {
    let shape = |command: Command| -> serde_json::Value {
        serde_json::from_str(&command.to_json()).unwrap()
    };
    assert_eq!(
        shape(Command::Play {
            uri: Some(ONE.into())
        }),
        json!({"type": "command", "command": "play", "uri": ONE})
    );
    assert_eq!(
        shape(Command::Play { uri: None }),
        json!({"type": "command", "command": "play"})
    );
    assert_eq!(
        shape(Command::Seek {
            position_ms: 30_000
        }),
        json!({"type": "command", "command": "seek", "position_ms": 30_000})
    );
}

#[test]
fn a_track_counts_as_started_only_once_the_new_play_shows() {
    let mut player = Player::playing();
    player.load(ONE, 0);
    // Still about the play before.
    player.status("playing");
    player.at(90_000);
    assert_eq!(player.changes(), [EngineEvent::Loading { uri: ONE.into() }]);
    player.track_starts(ONE);
    assert_eq!(player.changes(), [playing(ONE, 0)]);
}

#[test]
fn quick_skips_land_on_the_last_track() {
    let mut player = Player::paired();
    player.load(ONE, 0);
    player.load(TWO, 0);
    player.load(ONE, 0);
    player.steps();
    for uri in [ONE, TWO, ONE] {
        player.confirms_play();
        player.changes_to(uri);
    }
    player.status("buffering");
    player.status("playing");
    assert_eq!(player.changes(), [playing(ONE, 0)]);
}

#[test]
fn a_late_message_about_a_skipped_track_is_not_a_takeover() {
    let mut player = Player::playing();
    player.wait(Duration::from_millis(500));
    player.changes_to(TWO);
    player.status("playing");
    player.changes_to(ONE);
    player.status("playing");
    assert_eq!(player.changes(), [playing(ONE, 0)]);
}

#[test]
fn the_track_starting_over_is_its_end() {
    let mut player = Player::playing();
    player.wait(Duration::from_millis(u64::from(LENGTH_MS) - 500));
    player.at(LENGTH_MS - 500);
    player.steps();
    player.wait(Duration::from_millis(500));
    player.status("buffering");
    assert_eq!(player.changes(), []);
    player.at(0);
    assert_eq!(player.changes(), [ended(ONE)]);
}

#[test]
fn another_track_or_silence_at_the_end_is_the_end() {
    for sign in ["other", "paused", "idle"] {
        let mut player = Player::playing();
        player.wait(Duration::from_millis(u64::from(LENGTH_MS) - 100));
        player.steps();
        match sign {
            "other" => player.changes_to(TWO),
            status => player.status(status),
        }
        assert_eq!(player.changes(), [ended(ONE)], "{sign}");
    }
}

#[test]
fn an_end_without_any_sign_is_asked_about_and_then_assumed() {
    let mut player = Player::playing();
    player.wait(Duration::from_millis(u64::from(LENGTH_MS) + 2_500));
    assert!(player.steps().contains(&Step::Send(Command::GetState)));
    player.wait(Duration::from_secs(6));
    assert_eq!(player.changes(), [ended(ONE)]);
}

#[test]
fn a_pause_near_the_end_and_a_seek_back_from_it_are_not_the_end() {
    let mut player = Player::playing();
    player.wait(Duration::from_millis(u64::from(LENGTH_MS) - 1_000));
    player.steps();
    player.deck.pause();
    player.status("paused");
    assert_eq!(player.changes(), [paused(ONE, LENGTH_MS - 998)]);

    let now = player.now;
    player.deck.seek(0, now);
    player.at(0);
    assert_eq!(player.changes(), []);
}

#[test]
fn positions_from_before_a_seek_are_dropped() {
    let mut player = Player::playing();
    let now = player.now;
    player.deck.seek(100_000, now);
    player.at(5_000);
    assert_eq!(player.deck.position(now), None);
    player.at(100_010);
    assert_eq!(
        player.deck.position(now),
        Some(EngineEvent::Position {
            uri: ONE.into(),
            position_ms: 100_010
        })
    );
}

#[test]
fn another_track_midway_is_the_listener_and_is_left_alone() {
    let mut player = Player::playing();
    player.wait(Duration::from_secs(60));
    player.steps();
    player.changes_to(TWO);
    player.status("playing");
    player.wait(Duration::from_secs(2));
    assert_eq!(
        player.steps(),
        [Step::Report(paused(ONE, 60_002))],
        "nothing may be sent to Soloist"
    );

    // Play brings the track back to where it was.
    let now = player.now;
    player.deck.play(now);
    player.steps();
    player.track_starts(ONE);
    let steps = player.steps();
    assert!(steps.contains(&Step::Report(playing(ONE, 60_002))));
    assert!(steps.contains(&Step::Send(Command::Seek {
        position_ms: 60_002
    })));
}

#[test]
fn a_restored_track_is_sent_only_when_played() {
    let mut player = Player::paired();
    let now = player.now;
    player.deck.load(ONE.into(), false, 30_000, now);
    assert_eq!(player.steps(), [Step::Report(paused(ONE, 30_000))]);
    player.deck.play(now);
    assert!(player.steps().contains(&Step::Send(Command::Play {
        uri: Some(ONE.into())
    })));
}

#[test]
fn what_soloist_plays_after_the_queue_has_ended_is_paused() {
    let mut player = Player::playing();
    player.wait(Duration::from_millis(u64::from(LENGTH_MS)));
    player.changes_to(TWO);
    player.status("playing");
    player.steps();
    player.wait(Duration::from_millis(1_100));
    assert_eq!(player.steps(), [Step::Send(Command::Pause)]);
}

#[test]
fn an_unpaired_soloist_says_so() {
    let mut player = Player::paired();
    player.hears(json!({"type": "auth_state", "logged_in": false}));
    player.load(ONE, 0);
    assert!(matches!(
        player.changes().last(),
        Some(EngineEvent::Failed { reason, .. }) if reason.contains("device list")
    ));
}

#[test]
fn endless_loading_stops_playback_where_it_was() {
    let mut player = Player::playing();
    player.wait(Duration::from_secs(10));
    player.steps();
    player.status("buffering");
    player.wait(Duration::from_secs(21));
    assert!(matches!(
        player.changes().as_slice(),
        [EngineEvent::Failed {
            position_ms: 10_002,
            ..
        }]
    ));
}

/// Takes one connection as Soloist would and answers the first play.
async fn answer_a_play(listener: &TcpListener) -> WebSocketStream<tokio::net::TcpStream> {
    let (stream, _) = listener.accept().await.unwrap();
    let mut socket = accept_async(stream).await.unwrap();
    let auth = json!({"type": "auth_state", "logged_in": true, "is_active": true});
    socket.send(Frame::text(auth.to_string())).await.unwrap();
    while let Some(Ok(frame)) = socket.next().await {
        let command: serde_json::Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        if command["command"] == "play" {
            break;
        }
    }
    for message in [
        json!({"type": "command_result", "command": "play"}),
        json!({"type": "context_changed", "context": {}}),
        json!({"type": "track_changed", "item": item(ONE)}),
        json!({"type": "playback_changed", "status": "buffering"}),
        json!({"type": "playback_changed", "status": "playing"}),
    ] {
        socket.send(Frame::text(message.to_string())).await.unwrap();
    }
    socket
}

async fn next_change(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<EngineEvent>,
) -> EngineEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match events.recv().await.expect("a running engine") {
                EngineEvent::Position { .. } => {}
                event => return event,
            }
        }
    })
    .await
    .expect("a report from the engine")
}

#[tokio::test]
async fn a_lost_connection_stops_playback_and_play_opens_a_new_one() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let engine = SoloistEngine::run(Source::Port(listener.local_addr().unwrap().port()));
    let mut events = engine.events();
    engine.load(ONE.into(), true, 0);

    let loading = EngineEvent::Loading { uri: ONE.into() };
    let socket = answer_a_play(&listener).await;
    assert_eq!(next_change(&mut events).await, loading);
    assert_eq!(next_change(&mut events).await, playing(ONE, 0));

    drop(socket);
    assert!(matches!(
        next_change(&mut events).await,
        EngineEvent::Failed { .. }
    ));

    engine.play();
    let _socket = answer_a_play(&listener).await;
    assert_eq!(next_change(&mut events).await, loading);
    assert!(matches!(
        next_change(&mut events).await,
        EngineEvent::Playing { .. }
    ));
}
