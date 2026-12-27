//! The message order here is the one Soloist 2.1.1 sent on Windows in the
//! first hand test, shortened to what the deck reads.

use std::time::{Duration, Instant};

use futures::{SinkExt as _, StreamExt as _};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message as Frame};

use super::{
    EngineEvent, SignIn, SoloistEngine, Source,
    deck::{Deck, Step},
    protocol::{Clock, Command, Message},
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

    /// Music was chosen, here or on another device.
    fn context_changes(&mut self) {
        self.hears(json!({"type": "context_changed", "context": {"uri": "spotify:album:x"}}));
    }

    /// The full state, which comes last when a track changes.
    fn state(&mut self, uri: &str) {
        self.hears(json!({
            "type": "playback_state", "status": "playing", "item": item(uri), "is_active": true
        }));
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
        let until = self.now + time;
        while self.now < until {
            self.now = until.min(self.now + Duration::from_millis(250));
            self.deck.tick(self.now);
        }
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

    /// The answer to a play command for a track that cannot be played.
    fn falls_idle(&mut self) {
        self.confirms_play();
        self.status("idle");
        self.wait(Duration::from_millis(2_250));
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
            "other" => {
                player.changes_to(TWO);
                player.state(TWO);
            }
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
    player.context_changes();
    player.status("playing");
    player.state(TWO);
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

/// Soloist may move on seconds before the end that Windence expects.
#[test]
fn soloist_moving_on_by_itself_is_the_end() {
    let early = Duration::from_millis(u64::from(LENGTH_MS) - 3_000);
    let mut player = Player::playing();
    player.wait(early);
    player.steps();
    player.changes_to(TWO);
    player.status("playing");
    assert_eq!(player.changes(), [], "it may still be the listener");
    player.state(TWO);
    assert_eq!(player.changes(), [ended(ONE)]);
    // The queue has nothing more, so Soloist's own song is paused.
    player.wait(Duration::from_millis(1_100));
    assert_eq!(player.steps(), [Step::Send(Command::Pause)]);

    // Without the full state it is settled a moment later.
    let mut player = Player::playing();
    player.wait(early);
    player.steps();
    player.changes_to(TWO);
    player.wait(Duration::from_millis(750));
    assert_eq!(player.changes(), [ended(ONE)]);
}

#[test]
fn a_song_chosen_shortly_before_the_end_is_the_listener() {
    for (left_ms, context_first) in [(3_000, false), (3_000, true), (1_000, false), (1_000, true)] {
        let mut player = Player::playing();
        player.wait(Duration::from_millis(u64::from(LENGTH_MS - left_ms)));
        player.steps();
        if context_first {
            player.context_changes();
            player.changes_to(TWO);
        } else {
            player.changes_to(TWO);
            player.context_changes();
        }
        player.state(TWO);
        player.wait(Duration::from_secs(5));
        assert_eq!(
            player.steps(),
            [Step::Report(paused(ONE, LENGTH_MS - left_ms + 2))],
            "{left_ms} ms left, context first: {context_first}"
        );
    }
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
    player.state(TWO);
    player.steps();
    player.wait(Duration::from_millis(1_100));
    assert_eq!(player.steps(), [Step::Send(Command::Pause)]);
}

#[test]
fn a_start_waits_for_the_sign_in_and_then_says_that_it_is_missing() {
    let signed_out = json!({"type": "auth_state", "logged_in": false});
    let mut player = Player::paired();
    player.hears(signed_out.clone());
    player.load(ONE, 0);
    player.wait(Duration::from_secs(3));
    assert_eq!(player.changes(), [EngineEvent::Loading { uri: ONE.into() }]);
    player.hears(json!({"type": "auth_state", "logged_in": true, "is_active": true}));
    assert!(player.steps().contains(&Step::Send(Command::Play {
        uri: Some(ONE.into())
    })));

    player.hears(signed_out);
    player.load(TWO, 0);
    player.wait(Duration::from_secs(21));
    assert!(matches!(
        player.changes().last(),
        Some(EngineEvent::Failed { reason, .. }) if reason.contains("device list")
    ));
}

#[test]
fn a_track_that_cannot_be_played_is_skipped_but_not_a_whole_queue() {
    let unavailable = EngineEvent::Unavailable { uri: TWO.into() };
    let mut player = Player::playing();
    for _ in 0..2 {
        player.load(TWO, 0);
        player.falls_idle();
        assert_eq!(player.changes().last(), Some(&unavailable));
    }
    // One that plays starts the count again.
    player.load(ONE, 0);
    player.track_starts(ONE);
    for _ in 0..2 {
        player.load(TWO, 0);
        player.falls_idle();
        assert_eq!(player.changes().last(), Some(&unavailable));
    }
    player.load(TWO, 0);
    player.falls_idle();
    assert!(matches!(
        player.changes().last(),
        Some(EngineEvent::Failed { .. })
    ));
}

#[test]
fn soloist_starts_afresh_after_giving_up_on_failed_starts() {
    let mut player = Player::playing();
    player.load(TWO, 0);
    player.falls_idle();
    player.steps();
    let now = player.now;
    player.deck.give_up(now);
    player.load(TWO, 0);
    let steps = player.steps();
    assert!(steps.contains(&Step::Reopen));
    assert!(!steps.iter().any(|step| matches!(step, Step::Send(_))));

    player.hears(json!({"type": "auth_state", "logged_in": true, "is_active": false}));
    player.steps();
    player.track_starts(TWO);
    assert_eq!(player.changes(), [playing(TWO, 0)]);
}

#[test]
fn sleep_does_not_end_the_track() {
    let mut player = Player::playing();
    player.wait(Duration::from_secs(10));
    player.steps();
    player.now += Duration::from_secs(600);
    let now = player.now;
    player.deck.tick(now);
    player.wait(Duration::from_secs(10));
    assert_eq!(player.changes(), []);
}

#[test]
fn sleep_does_not_cut_short_the_wait_for_an_answer() {
    // Asked what became of an overdue track.
    let mut player = Player::playing();
    player.wait(Duration::from_millis(u64::from(LENGTH_MS) + 2_250));
    player.steps();
    player.now += Duration::from_secs(600);
    let now = player.now;
    player.deck.tick(now);
    player.wait(Duration::from_millis(500));
    assert_eq!(player.changes(), []);

    // Idle for a moment after a start.
    let mut player = Player::paired();
    player.load(ONE, 0);
    player.confirms_play();
    player.status("idle");
    player.wait(Duration::from_millis(500));
    player.steps();
    player.now += Duration::from_secs(600);
    let now = player.now;
    player.deck.tick(now);
    assert_eq!(player.changes(), []);
}

#[test]
fn the_end_right_after_the_start_is_still_the_end() {
    let mut player = Player::playing();
    let now = player.now;
    player.deck.seek(LENGTH_MS - 1_000, now);
    player.at(LENGTH_MS - 1_000);
    player.wait(Duration::from_secs(1));
    player.changes_to(TWO);
    player.state(TWO);
    assert_eq!(player.changes(), [ended(ONE)]);
}

#[test]
fn a_track_replaced_by_another_release_ends_on_time() {
    const RELEASE: &str = "spotify:track:one-remastered";
    let mut player = Player::paired();
    player.load(ONE, 0);
    player.track_starts(RELEASE);
    player.wait(Duration::from_millis(3_250));
    assert_eq!(player.changes().last(), Some(&playing(ONE, 0)));
    let left = u64::from(LENGTH_MS) - 3_250;
    player.wait(Duration::from_millis(left));
    player.changes_to(TWO);
    player.state(TWO);
    assert_eq!(player.changes(), [ended(ONE)]);
}

#[test]
fn a_track_stopped_while_it_starts_does_not_play_on() {
    let mut player = Player::paired();
    player.load(ONE, 0);
    player.confirms_play();
    let now = player.now;
    player.deck.stop(now);
    player.wait(Duration::from_secs(8));
    player.steps();
    player.changes_to(ONE);
    player.status("playing");
    player.wait(Duration::from_millis(250));
    assert_eq!(player.steps(), [Step::Send(Command::Pause)]);
}

#[test]
fn a_resume_is_told_apart_by_who_asked() {
    let mut player = Player::playing();
    player.status("paused");
    player.status("playing");
    assert!(matches!(
        player.changes().as_slice(),
        [EngineEvent::Paused { .. }, EngineEvent::Resumed { .. }]
    ));

    // A quick pause and play: the play must go out before the pause shows.
    let now = player.now;
    player.deck.pause();
    player.deck.play(now);
    assert_eq!(
        player.steps(),
        [
            Step::Send(Command::Pause),
            Step::Send(Command::Play { uri: None })
        ]
    );
    player.status("paused");
    player.status("playing");
    assert!(matches!(
        player.changes().as_slice(),
        [EngineEvent::Paused { .. }, EngineEvent::Playing { .. }]
    ));
}

#[test]
fn a_takeover_by_another_device_pauses_the_track() {
    let mut player = Player::playing();
    player.wait(Duration::from_secs(5));
    player.steps();
    player.hears(json!({"type": "device_changed", "is_active": false, "device_name": "Phone"}));
    assert_eq!(player.changes(), [paused(ONE, 5_002)]);
    let now = player.now;
    player.deck.play(now);
    assert!(player.steps().contains(&Step::Send(Command::Activate)));
}

#[test]
fn an_old_position_is_brought_up_to_date() {
    let mut clock = Clock::default();
    let mut read = |position_ms: u32, timestamp_ms: u32, speed: f64, unix_ms: f64| {
        let mut message: Message = serde_json::from_value(json!({
            "type": "position_sync",
            "position": {"position_ms": position_ms, "timestamp_ms": timestamp_ms, "speed": speed}
        }))
        .unwrap();
        clock.update(&mut message, unix_ms);
        match message {
            Message::PositionSync { position } => position.ms(),
            _ => unreachable!(),
        }
    };
    // Soloist's clock runs 5 s behind. Only the message's age may count.
    assert_eq!(read(1_000, 10_000, 1., 15_000.), 1_000);
    assert_eq!(read(1_000, 10_000, 1., 25_000.), 11_000);
    assert_eq!(read(1_000, 10_000, 0., 25_000.), 1_000);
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

#[tokio::test]
async fn quitting_ends_the_engine_for_every_handle() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let engine = SoloistEngine::run(Source::Port(listener.local_addr().unwrap().port()));
    let mut sign_in = engine.sign_in();
    let other = engine.clone();
    other.load(ONE.into(), true, 0);
    let _socket = answer_a_play(&listener).await;
    sign_in
        .wait_for(|known| *known == SignIn::Done)
        .await
        .unwrap();

    assert!(!other.has_quit());
    tokio::time::timeout(Duration::from_secs(5), engine.quit())
        .await
        .expect("a prompt end");
    assert!(other.has_quit());
}
