//! Follows one track at a time on Soloist and works out what became of it.
//!
//! Windence keeps the queue, so Soloist is only ever given the current track.
//! It has no message for "the track has ended": it repeats the track, moves on
//! to one of its own, or falls silent. The end is read from those signs. There
//! is no clock or socket in here; both are passed in, which keeps it testable.

use std::time::{Duration, Instant};

use super::protocol::{Command, Item, Message, Position, Status};
use crate::engine::EngineEvent;

/// How close to its end a track must be for what follows to count as its end.
const END_WINDOW_MS: u32 = 2_000;
/// A position this early, right after the end, is the track starting over.
const RESTART_WINDOW_MS: u32 = 3_000;
/// How long a start may take, with the program's own start included.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How long Soloist may buffer in the middle of a track.
const STALL_TIMEOUT: Duration = Duration::from_secs(20);
/// Quick skips leave messages about earlier tracks behind. For this long after
/// a start, another track is one of those rather than the listener's choice.
const SETTLE_TIME: Duration = Duration::from_secs(3);
/// How long to wait for a seek to show before believing other positions.
const SEEK_TIMEOUT: Duration = Duration::from_secs(3);
/// How far a position may be from a seek's target and still be its result.
const SEEK_TOLERANCE_MS: u32 = 1_500;
/// After a track ends, the queue gets this long to start the next one before
/// whatever Soloist plays by itself is paused.
const NEXT_TRACK_GRACE: Duration = Duration::from_secs(1);
/// For how long after that Soloist is kept quiet. Music that starts later was
/// started by the listener somewhere else.
const HUSH_TIME: Duration = Duration::from_secs(5);
const POSITION_INTERVAL: Duration = Duration::from_secs(1);

const NOT_PAIRED: &str =
    "Soloist is not connected to Spotify. Choose Windence in the Spotify app's device list";

/// What the deck wants done, in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    /// Start the program and connect to it.
    Open,
    Send(Command),
    Report(EngineEvent),
}

struct Track {
    uri: String,
    phase: Phase,
}

enum Phase {
    /// Soloist has not been given the track. It starts here when played.
    Parked {
        position_ms: u32,
    },
    Starting(Starting),
    Live(Live),
}

struct Starting {
    since: Instant,
    position_ms: u32,
    /// Whether the play command has gone out; it waits for the connection.
    sent: bool,
    /// Whether anything has changed since Soloist took the command. Until
    /// then its state is still that of the track before.
    moved: bool,
    then_pause: bool,
}

struct Live {
    since: Instant,
    /// The track Soloist names. Spotify may put another release in its place.
    item: String,
    duration_ms: Option<u32>,
    /// Where the track was at `at`.
    position_ms: u32,
    at: Instant,
    status: Status,
    status_since: Instant,
    seek: Option<(u32, Instant)>,
    /// We asked for the pause, so one near the end is not the end.
    pausing: bool,
    /// The track should be over, and Soloist was asked what it is doing.
    asked: bool,
    reported_at: Instant,
}

impl Live {
    /// Where the track should be by now if nothing has gone wrong.
    fn projected(&self, now: Instant) -> u32 {
        let elapsed = match self.status {
            Status::Playing => now.saturating_duration_since(self.at).as_millis() as u32,
            _ => 0,
        };
        self.position_ms.saturating_add(elapsed)
    }

    fn position(&self, now: Instant) -> u32 {
        let position = self.projected(now);
        self.duration_ms.map_or(position, |end| position.min(end))
    }

    fn near_end(&self, now: Instant) -> bool {
        self.duration_ms
            .is_some_and(|end| self.projected(now).saturating_add(END_WINDOW_MS) >= end)
    }
}

#[derive(Default)]
pub(super) struct Deck {
    track: Option<Track>,
    /// Whether Soloist is connected and paired. `None` until it says so.
    signed_in: Option<bool>,
    active: bool,
    /// Whether shuffle and repeat are known to be off.
    prepared: bool,
    volume: Option<u8>,
    /// Play commands Soloist has not confirmed yet. Messages that arrive
    /// before the last one is confirmed are about earlier tracks.
    unconfirmed_plays: u32,
    /// What Soloist last said it holds.
    item: Item,
    status: Status,
    hush: Option<Instant>,
    steps: Vec<Step>,
}

impl Deck {
    /// Hands over what has to be done since the last call.
    pub(super) fn take_steps(&mut self) -> Vec<Step> {
        std::mem::take(&mut self.steps)
    }

    pub(super) fn load(&mut self, uri: String, playing: bool, position_ms: u32, now: Instant) {
        self.track = Some(Track {
            uri: uri.clone(),
            phase: Phase::Parked { position_ms },
        });
        if playing {
            self.report(EngineEvent::Loading { uri });
            self.start(position_ms, now);
        } else {
            self.silence(now);
            self.report(EngineEvent::Paused { uri, position_ms });
        }
    }

    pub(super) fn play(&mut self, now: Instant) {
        let Some(track) = &mut self.track else { return };
        match &mut track.phase {
            Phase::Parked { position_ms } => {
                let position_ms = *position_ms;
                let uri = track.uri.clone();
                self.report(EngineEvent::Loading { uri });
                self.start(position_ms, now);
            }
            Phase::Starting(starting) => starting.then_pause = false,
            Phase::Live(live) => {
                live.pausing = false;
                self.send_play(None);
            }
        }
    }

    pub(super) fn pause(&mut self) {
        match self.track.as_mut().map(|track| &mut track.phase) {
            Some(Phase::Starting(starting)) => starting.then_pause = true,
            Some(Phase::Live(live)) => {
                live.pausing = true;
                self.send(Command::Pause);
            }
            _ => {}
        }
    }

    pub(super) fn seek(&mut self, position_ms: u32, now: Instant) {
        let Some(track) = &mut self.track else { return };
        match &mut track.phase {
            Phase::Parked { position_ms: at } => *at = position_ms,
            Phase::Starting(starting) => starting.position_ms = position_ms,
            Phase::Live(live) => {
                live.position_ms = position_ms;
                live.at = now;
                live.seek = Some((position_ms, now));
                live.asked = false;
                self.send(Command::Seek { position_ms });
            }
        }
    }

    pub(super) fn set_volume(&mut self, volume: u8) {
        self.volume = Some(volume);
        if self.signed_in == Some(true) {
            self.send(Command::SetVolume { volume });
        }
    }

    pub(super) fn stop(&mut self, now: Instant) {
        self.track = None;
        self.silence(now);
    }

    /// The current position, unless a seek is still on its way.
    pub(super) fn position(&self, now: Instant) -> Option<EngineEvent> {
        let track = self.track.as_ref()?;
        let position_ms = match &track.phase {
            Phase::Parked { position_ms } => *position_ms,
            Phase::Live(live) if live.seek.is_none() => live.position(now),
            _ => return None,
        };
        Some(EngineEvent::Position {
            uri: track.uri.clone(),
            position_ms,
        })
    }

    /// The program or the connection is gone.
    pub(super) fn closed(&mut self, reason: &str, now: Instant) {
        self.signed_in = None;
        self.active = false;
        self.prepared = false;
        self.unconfirmed_plays = 0;
        self.item = Item::default();
        self.status = Status::Idle;
        self.hush = None;
        self.fail(reason, now);
    }

    pub(super) fn receive(&mut self, message: Message, now: Instant) {
        match message {
            Message::AuthState {
                logged_in,
                is_active,
            } => self.auth_changed(logged_in, is_active, now),
            Message::CommandResult { command } if command == "play" => {
                self.unconfirmed_plays = self.unconfirmed_plays.saturating_sub(1);
            }
            Message::Error { message } => self.refused(&message, now),
            Message::TrackChanged { item } => {
                self.item = item.unwrap_or_default();
                self.moved();
                self.settle(None, now);
            }
            Message::PlaybackChanged { status } => {
                self.status = status;
                if status == Status::Buffering {
                    self.moved();
                }
                self.settle(None, now);
            }
            Message::PlaybackState {
                status,
                item,
                position,
            } => {
                self.status = status;
                if let Some(item) = item.filter(|item| !item.uri.is_empty()) {
                    self.item = item;
                }
                self.settle(position, now);
            }
            Message::PositionSync { position } => self.settle(Some(position), now),
            Message::CommandResult { .. } | Message::Other => {}
        }
    }

    /// Called a few times a second for what no message announces.
    pub(super) fn tick(&mut self, now: Instant) {
        if let Some(from) = self.hush
            && now >= from
        {
            if now >= from + HUSH_TIME {
                self.hush = None;
            } else if self.status == Status::Playing {
                self.hush = None;
                self.send(Command::Pause);
            }
        }
        let Some(track) = &mut self.track else { return };
        match &mut track.phase {
            Phase::Parked { .. } => {}
            Phase::Starting(starting) => {
                if now >= starting.since + START_TIMEOUT {
                    self.fail("Soloist did not start the track", now);
                } else {
                    self.settle(None, now);
                }
            }
            Phase::Live(live) => {
                let overdue = live
                    .duration_ms
                    .map_or(0, |end| live.projected(now).saturating_sub(end));
                if live.status == Status::Buffering && now >= live.status_since + STALL_TIMEOUT {
                    self.fail("Soloist stopped loading the track", now);
                } else if overdue >= 4 * END_WINDOW_MS {
                    self.ended(now);
                } else if overdue >= END_WINDOW_MS && !live.asked {
                    live.asked = true;
                    self.send(Command::GetState);
                } else if live.status == Status::Playing
                    && live.seek.is_none()
                    && now >= live.reported_at + POSITION_INTERVAL
                {
                    live.reported_at = now;
                    let position_ms = live.position(now);
                    let uri = track.uri.clone();
                    self.report(EngineEvent::Position { uri, position_ms });
                }
            }
        }
    }

    fn auth_changed(&mut self, signed_in: bool, active: bool, now: Instant) {
        let was_signed_in = self.signed_in.replace(signed_in) == Some(true);
        self.active = active;
        self.prepared &= active;
        if signed_in
            && !was_signed_in
            && let Some(volume) = self.volume
        {
            self.send(Command::SetVolume { volume });
        }
        match self.track.as_ref().map(|track| &track.phase) {
            Some(Phase::Starting(starting)) if !starting.sent => self.begin(now),
            // Another device took over. Its music is left alone, and Play
            // brings the track back here.
            Some(Phase::Live(_)) if !active => self.let_go(now),
            _ => {}
        }
    }

    fn refused(&mut self, message: &str, now: Instant) {
        log::warn!("soloist: {message}");
        if self.unconfirmed_plays > 0 {
            self.unconfirmed_plays -= 1;
            self.fail(&format!("Soloist: {message}"), now);
        } else if let Some(Track {
            phase: Phase::Live(live),
            ..
        }) = &mut self.track
        {
            live.seek = None;
        }
    }

    /// Notes that Soloist has begun to act on the latest play command.
    fn moved(&mut self) {
        if self.unconfirmed_plays == 0
            && let Some(Track {
                phase: Phase::Starting(starting),
                ..
            }) = &mut self.track
            && starting.sent
        {
            starting.moved = true;
            // "Playing" was said of the track before.
            self.status = Status::Buffering;
        }
    }

    /// Puts the current track to play from `position_ms`.
    fn start(&mut self, position_ms: u32, now: Instant) {
        self.hush = None;
        let Some(track) = &mut self.track else { return };
        track.phase = Phase::Starting(Starting {
            since: now,
            position_ms,
            sent: false,
            moved: false,
            then_pause: false,
        });
        if self.signed_in.is_some() {
            self.begin(now);
        } else {
            self.steps.push(Step::Open);
        }
    }

    /// Sends the start, now that Soloist is there to take it.
    fn begin(&mut self, now: Instant) {
        if self.signed_in != Some(true) {
            self.fail(NOT_PAIRED, now);
            return;
        }
        let Some(track) = &mut self.track else { return };
        let Phase::Starting(starting) = &mut track.phase else {
            return;
        };
        starting.sent = true;
        starting.since = now;
        let uri = track.uri.clone();
        if !self.active {
            self.send(Command::Activate);
        }
        if !self.prepared {
            self.prepared = true;
            self.send(Command::SetShuffle { enabled: false });
            self.send(Command::SetRepeatContext { enabled: false });
            self.send(Command::SetRepeatTrack { enabled: false });
        }
        self.send_play(Some(uri));
    }

    /// Fits what Soloist last said to the track it was given.
    fn settle(&mut self, position: Option<Position>, now: Instant) {
        let Some(track) = &mut self.track else { return };
        match &mut track.phase {
            Phase::Parked { .. } => {}
            Phase::Starting(starting) => {
                let ours = self.item.uri == track.uri || now >= starting.since + SETTLE_TIME;
                if self.unconfirmed_plays > 0
                    || !starting.moved
                    || self.status != Status::Playing
                    || !ours
                {
                    return;
                }
                let (from, then_pause) = (starting.position_ms, starting.then_pause);
                track.phase = Phase::Live(Live {
                    since: now,
                    item: self.item.uri.clone(),
                    duration_ms: self.item.duration_ms(),
                    position_ms: from,
                    at: now,
                    status: Status::Playing,
                    status_since: now,
                    seek: (from > 0).then_some((from, now)),
                    pausing: then_pause,
                    asked: false,
                    reported_at: now,
                });
                let uri = track.uri.clone();
                self.report(EngineEvent::Playing {
                    uri,
                    position_ms: from,
                });
                if from > 0 {
                    self.send(Command::Seek { position_ms: from });
                }
                if then_pause {
                    self.send(Command::Pause);
                }
            }
            Phase::Live(live) => {
                if self.item.uri != live.item {
                    if now < live.since + SETTLE_TIME {
                        track.phase = Phase::Starting(Starting {
                            since: live.since,
                            position_ms: 0,
                            sent: true,
                            moved: true,
                            then_pause: live.pausing,
                        });
                    } else if live.near_end(now) || live.duration_ms.is_none() {
                        self.ended(now);
                    } else {
                        self.let_go(now);
                    }
                    return;
                }
                live.duration_ms = self.item.duration_ms().or(live.duration_ms);
                if let Some(position) = position.map(|position| position.ms()) {
                    match live.seek {
                        Some((target, since))
                            if position.abs_diff(target) > SEEK_TOLERANCE_MS
                                && now < since + SEEK_TIMEOUT =>
                        {
                            // From before the seek.
                        }
                        None if position < RESTART_WINDOW_MS && live.near_end(now) => {
                            self.ended(now);
                            return;
                        }
                        _ => {
                            live.seek = None;
                            live.position_ms = position;
                            live.at = now;
                            live.asked = false;
                        }
                    }
                }
                self.status_changed(now);
            }
        }
    }

    /// Reports a pause, a resume or the end from a change of status.
    fn status_changed(&mut self, now: Instant) {
        let status = self.status;
        let Some(track) = &mut self.track else { return };
        let Phase::Live(live) = &mut track.phase else {
            return;
        };
        if live.status == status {
            return;
        }
        let position_ms = live.position(now);
        let over = live.near_end(now) && !live.pausing;
        live.position_ms = position_ms;
        live.at = now;
        live.status = status;
        live.status_since = now;
        // The pause has shown; a resume may now come from anywhere.
        live.pausing &= status != Status::Paused;
        let uri = track.uri.clone();
        match status {
            Status::Buffering => {}
            Status::Playing => self.report(EngineEvent::Playing { uri, position_ms }),
            Status::Paused | Status::Idle if over => self.ended(now),
            Status::Paused => self.report(EngineEvent::Paused { uri, position_ms }),
            Status::Idle => self.let_go(now),
        }
    }

    fn ended(&mut self, now: Instant) {
        if let Some(track) = self.track.take() {
            self.hush = Some(now + NEXT_TRACK_GRACE);
            self.report(EngineEvent::Ended { uri: track.uri });
        }
    }

    /// Soloist no longer plays our track: shows it paused where it was.
    fn let_go(&mut self, now: Instant) {
        if let Some((uri, position_ms)) = self.park(now) {
            self.report(EngineEvent::Paused { uri, position_ms });
        }
    }

    fn fail(&mut self, reason: &str, now: Instant) {
        if let Some((uri, position_ms)) = self.park(now) {
            self.report(EngineEvent::Failed {
                uri,
                position_ms,
                reason: reason.to_owned(),
            });
        }
    }

    /// Takes the track off Soloist but keeps its place. `None` if it was not
    /// on Soloist.
    fn park(&mut self, now: Instant) -> Option<(String, u32)> {
        let track = self.track.as_mut()?;
        let position_ms = match &track.phase {
            Phase::Parked { .. } => return None,
            Phase::Starting(starting) => starting.position_ms,
            Phase::Live(live) => live.position(now),
        };
        track.phase = Phase::Parked { position_ms };
        Some((track.uri.clone(), position_ms))
    }

    /// Stops what Soloist plays, including a track that is still starting.
    fn silence(&mut self, now: Instant) {
        if self.unconfirmed_plays > 0 || matches!(self.status, Status::Playing | Status::Buffering)
        {
            self.send(Command::Pause);
            self.hush = Some(now + NEXT_TRACK_GRACE);
        }
    }

    fn send_play(&mut self, uri: Option<String>) {
        self.unconfirmed_plays += 1;
        self.send(Command::Play { uri });
    }

    fn send(&mut self, command: Command) {
        self.steps.push(Step::Send(command));
    }

    fn report(&mut self, event: EngineEvent) {
        self.steps.push(Step::Report(event));
    }
}
