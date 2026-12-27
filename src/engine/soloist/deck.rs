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
/// Soloist falls idle, without an error, on a track it cannot play. A start
/// that stays idle for this long has failed.
const IDLE_TIMEOUT: Duration = Duration::from_secs(2);
/// After this many failed starts in a row the tracks are not the problem.
const MAX_FAILED_STARTS: u32 = 3;
/// Soloist connects to Windence before it has signed in to Spotify, and the
/// first sign-in takes a while.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(20);
/// How long Soloist gets to say what it is doing after a track is overdue.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(6);
/// No tick for this long means that the computer slept, and the music too.
const SLEEP_GAP: Duration = Duration::from_secs(5);
/// How long Soloist may buffer in the middle of a track.
const STALL_TIMEOUT: Duration = Duration::from_secs(20);
/// Quick skips leave messages about earlier tracks behind. For this long after
/// a start, another track is one of those rather than the listener's choice.
const SETTLE_TIME: Duration = Duration::from_secs(3);
/// When another track shows up, the word on whether somebody chose it comes a
/// few milliseconds before or after. This is how long it is waited for.
const CHOICE_TIME: Duration = Duration::from_millis(500);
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

const NOTHING_STARTS: &str =
    "Soloist could not start several tracks in a row. Check your internet connection";
const NOT_PAIRED: &str =
    "Soloist is not connected to Spotify. Choose Windence in the Spotify app's device list";

/// What the deck wants done, in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    /// Start the program and connect to it, unless that is done.
    Open,
    /// The same, but end the running one first.
    Reopen,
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
    /// Since when Soloist has been idle instead of loading.
    idle_since: Option<Instant>,
    /// The last position that came in, and when.
    heard: Option<(u32, Instant)>,
    then_pause: bool,
}

impl Starting {
    fn new(position_ms: u32, now: Instant) -> Self {
        Self {
            since: now,
            position_ms,
            sent: false,
            moved: false,
            idle_since: None,
            heard: None,
            then_pause: false,
        }
    }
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
    /// A pause has been reported, and nothing since.
    paused: bool,
    /// We asked for the music to go on.
    resuming: bool,
    /// When the track should have been over and Soloist was asked about it.
    asked: Option<Instant>,
    /// Since when Soloist names another track, while it is not yet clear why.
    replaced: Option<Instant>,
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
    /// Starts that failed since a track last played.
    failed_starts: u32,
    /// Whether to run Soloist afresh for the next start.
    reopen: bool,
    /// When music was last chosen, here or on another device.
    chosen_at: Option<Instant>,
    /// What Soloist last said it holds.
    item: Item,
    status: Status,
    /// From when and until when music that nobody asked for is paused.
    hush: Option<(Instant, Instant)>,
    last_tick: Option<Instant>,
    steps: Vec<Step>,
}

impl Deck {
    /// Hands over what has to be done since the last call.
    pub(super) fn take_steps(&mut self) -> Vec<Step> {
        std::mem::take(&mut self.steps)
    }

    pub(super) fn load(&mut self, uri: String, playing: bool, position_ms: u32, now: Instant) {
        let starting = self.is_starting();
        self.track = Some(Track {
            uri: uri.clone(),
            phase: Phase::Parked { position_ms },
        });
        if playing {
            self.report(EngineEvent::Loading { uri });
            self.start(position_ms, now);
        } else {
            self.silence(starting, now);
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
                if live.paused || std::mem::take(&mut live.pausing) {
                    live.resuming = true;
                    self.send_play(None);
                } else {
                    // It already plays, so no message will say so.
                    let (uri, position_ms) = (track.uri.clone(), live.position(now));
                    self.report(EngineEvent::Playing { uri, position_ms });
                }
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
                live.asked = None;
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
        let starting = self.is_starting();
        self.track = None;
        self.silence(starting, now);
    }

    /// Stops after a failure. See [`crate::engine::Engine::give_up`].
    pub(super) fn give_up(&mut self, now: Instant) {
        self.stop(now);
        self.reopen |= self.failed_starts > 0;
        self.failed_starts = 0;
    }

    pub(super) fn signed_in(&self) -> Option<bool> {
        self.signed_in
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
        self.forget();
        self.fail(reason, now);
    }

    /// Drops what the last run of the program said.
    fn forget(&mut self) {
        self.reopen = false;
        self.signed_in = None;
        self.active = false;
        self.prepared = false;
        self.unconfirmed_plays = 0;
        self.chosen_at = None;
        self.item = Item::default();
        self.status = Status::Idle;
        self.hush = None;
    }

    pub(super) fn receive(&mut self, message: Message, now: Instant) {
        match message {
            Message::AuthState {
                logged_in,
                is_active,
            } => self.auth_changed(logged_in, is_active, now),
            Message::DeviceChanged { is_active } => self.active_changed(is_active, now),
            Message::CommandResult { command } if command == "play" => {
                self.unconfirmed_plays = self.unconfirmed_plays.saturating_sub(1);
            }
            Message::Error { message } => self.refused(&message, now),
            Message::ContextChanged => {
                self.chosen_at = Some(now);
                self.settle(None, now);
            }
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
                self.note_idle(now);
                self.settle(None, now);
            }
            Message::PlaybackState {
                status,
                item,
                position,
                is_active,
            } => {
                self.status = status;
                self.note_idle(now);
                if let Some(item) = item.filter(|item| !item.uri.is_empty()) {
                    self.item = item;
                }
                self.settle(position, now);
                // This comes last, so nobody chose the other track.
                if self.is_replaced() {
                    self.ended(now);
                }
                if let Some(active) = is_active {
                    self.active_changed(active, now);
                }
            }
            Message::PositionSync { position } => self.settle(Some(position), now),
            Message::CommandResult { .. } | Message::Other => {}
        }
    }

    /// Called a few times a second for what no message announces.
    pub(super) fn tick(&mut self, now: Instant) {
        let slept = self
            .last_tick
            .replace(now)
            .map(|last| now.saturating_duration_since(last))
            .filter(|gap| *gap > SLEEP_GAP);
        if let Some((from, until)) = self.hush
            && now >= from
        {
            if now >= until {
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
                if let Some(gap) = slept {
                    starting.since += gap;
                    starting.idle_since = starting.idle_since.map(|since| since + gap);
                }
                let idle = starting
                    .idle_since
                    .is_some_and(|since| now >= since + IDLE_TIMEOUT);
                let signed_out = !starting.sent && self.signed_in == Some(false);
                if signed_out && now >= starting.since + SIGN_IN_TIMEOUT {
                    self.fail(NOT_PAIRED, now);
                } else if idle {
                    self.did_not_start(now);
                } else if now >= starting.since + START_TIMEOUT {
                    self.failed_starts += 1;
                    self.fail("Soloist did not start the track", now);
                } else {
                    self.settle(None, now);
                }
            }
            Phase::Live(live) => {
                if let Some(gap) = slept {
                    live.at += gap;
                    live.status_since += gap;
                    live.asked = None;
                    self.send(Command::GetState);
                    return;
                }
                if live.replaced.is_some() {
                    self.settle(None, now);
                    return;
                }
                let overdue = live
                    .duration_ms
                    .map_or(0, |end| live.projected(now).saturating_sub(end));
                if live.status == Status::Buffering && now >= live.status_since + STALL_TIMEOUT {
                    self.fail("Soloist stopped loading the track", now);
                } else if live
                    .asked
                    .is_some_and(|asked| overdue > 0 && now >= asked + ANSWER_TIMEOUT)
                {
                    self.ended(now);
                } else if overdue >= END_WINDOW_MS && live.asked.is_none() {
                    live.asked = Some(now);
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
        if signed_in
            && !was_signed_in
            && let Some(volume) = self.volume
        {
            self.send(Command::SetVolume { volume });
        }
        self.active_changed(active, now);
        self.begin(now);
    }

    fn active_changed(&mut self, active: bool, now: Instant) {
        self.active = active;
        self.prepared &= active;
        // Another device took over. Its music is left alone, and Play brings
        // the track back here.
        if !active
            && matches!(
                self.track,
                Some(Track {
                    phase: Phase::Live(_),
                    ..
                })
            )
        {
            self.let_go(now);
        }
    }

    fn refused(&mut self, message: &str, now: Instant) {
        log::warn!("soloist: {message}");
        // It may have been one of the shuffle and repeat commands.
        self.prepared = false;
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
            starting.idle_since = None;
            // "Playing" was said of the track before.
            self.status = Status::Buffering;
        }
    }

    /// Puts the current track to play from `position_ms`.
    fn start(&mut self, position_ms: u32, now: Instant) {
        self.hush = None;
        let Some(track) = &mut self.track else { return };
        track.phase = Phase::Starting(Starting::new(position_ms, now));
        if self.reopen {
            self.forget();
            self.steps.push(Step::Reopen);
        } else if self.signed_in.is_none() {
            self.steps.push(Step::Open);
        }
        self.begin(now);
    }

    /// Sends a start that is waiting, if Soloist is there to take it.
    fn begin(&mut self, now: Instant) {
        if self.signed_in != Some(true) {
            return;
        }
        let Some(track) = &mut self.track else { return };
        let Phase::Starting(starting) = &mut track.phase else {
            return;
        };
        if starting.sent {
            return;
        }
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
                if let Some(position) = position
                    && starting.moved
                {
                    starting.heard = Some((position.ms(), now));
                }
                let replaced = self.item.uri != track.uri;
                let ours = !replaced || now >= starting.since + SETTLE_TIME;
                if self.unconfirmed_plays > 0
                    || !starting.moved
                    || self.status != Status::Playing
                    || !ours
                {
                    return;
                }
                let (from, then_pause) = (starting.position_ms, starting.then_pause);
                // It took a while to be sure of a replaced track, so it is
                // already some way in.
                let (position_ms, at) = starting
                    .heard
                    .filter(|_| replaced && from == 0)
                    .unwrap_or((from, now));
                self.failed_starts = 0;
                track.phase = Phase::Live(Live {
                    since: now,
                    item: self.item.uri.clone(),
                    duration_ms: self.item.duration_ms(),
                    position_ms,
                    at,
                    status: Status::Playing,
                    status_since: now,
                    seek: (from > 0).then_some((from, now)),
                    pausing: then_pause,
                    paused: false,
                    resuming: false,
                    asked: None,
                    replaced: None,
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
                    let settling = now < live.since + SETTLE_TIME;
                    let chosen = self
                        .chosen_at
                        .is_some_and(|at| now.saturating_duration_since(at) < CHOICE_TIME);
                    if chosen && !settling {
                        self.let_go(now);
                    } else if live.near_end(now) || live.duration_ms.is_none() {
                        self.ended(now);
                    } else if settling {
                        track.phase = Phase::Starting(Starting {
                            sent: true,
                            moved: true,
                            then_pause: live.pausing,
                            ..Starting::new(live.seek.map_or(0, |(target, _)| target), live.since)
                        });
                    } else if now >= *live.replaced.get_or_insert(now) + CHOICE_TIME {
                        self.ended(now);
                    }
                    return;
                }
                live.replaced = None;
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
                        // Past the end: from before the computer slept.
                        _ if live
                            .duration_ms
                            .is_some_and(|end| position > end.saturating_add(END_WINDOW_MS)) => {}
                        _ => {
                            live.seek = None;
                            live.position_ms = position;
                            live.at = now;
                            if !live.near_end(now) {
                                live.asked = None;
                            }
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
        let resumed_elsewhere = live.paused && !live.resuming;
        match status {
            Status::Playing => (live.paused, live.resuming) = (false, false),
            Status::Paused => live.paused = true,
            Status::Buffering | Status::Idle => {}
        }
        let uri = track.uri.clone();
        match status {
            Status::Buffering => {}
            Status::Playing if resumed_elsewhere => {
                self.report(EngineEvent::Resumed { uri, position_ms });
            }
            Status::Playing => self.report(EngineEvent::Playing { uri, position_ms }),
            Status::Paused | Status::Idle if over => self.ended(now),
            Status::Paused => self.report(EngineEvent::Paused { uri, position_ms }),
            Status::Idle => self.let_go(now),
        }
    }

    fn is_replaced(&self) -> bool {
        matches!(
            &self.track,
            Some(Track {
                phase: Phase::Live(live),
                ..
            }) if live.replaced.is_some()
        )
    }

    /// Notes what a track's end or loss was read from.
    fn log_live(&self, outcome: &str, now: Instant) {
        if let Some(Track {
            uri,
            phase: Phase::Live(live),
        }) = &self.track
        {
            log::info!(
                "soloist: {outcome} {uri} at {} of {:?} ms; it holds {} ({:?}), music chosen {:?} ago",
                live.projected(now),
                live.duration_ms,
                self.item.uri,
                self.status,
                self.chosen_at.map(|at| now.saturating_duration_since(at)),
            );
        }
    }

    fn ended(&mut self, now: Instant) {
        self.log_live("ended", now);
        if let Some(track) = self.track.take() {
            self.hush = Some((now + NEXT_TRACK_GRACE, now + NEXT_TRACK_GRACE + HUSH_TIME));
            self.report(EngineEvent::Ended { uri: track.uri });
        }
    }

    /// Soloist no longer plays our track: shows it paused where it was.
    fn let_go(&mut self, now: Instant) {
        self.log_live("let go of", now);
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

    fn is_starting(&self) -> bool {
        matches!(
            &self.track,
            Some(Track {
                phase: Phase::Starting(starting),
                ..
            }) if starting.sent
        )
    }

    /// Stops what Soloist plays. A track that was still `starting` ignores
    /// the pause, so it is waited for.
    fn silence(&mut self, starting: bool, now: Instant) {
        if starting || matches!(self.status, Status::Playing | Status::Buffering) {
            self.send(Command::Pause);
            let time = if starting { START_TIMEOUT } else { HUSH_TIME };
            self.hush = Some((now + NEXT_TRACK_GRACE, now + time));
        }
    }

    /// Notes that Soloist answered the latest play command by falling idle.
    fn note_idle(&mut self, now: Instant) {
        if let Some(Track {
            phase: Phase::Starting(starting),
            ..
        }) = &mut self.track
        {
            if self.status != Status::Idle {
                starting.idle_since = None;
            } else if starting.sent && self.unconfirmed_plays == 0 {
                starting.idle_since.get_or_insert(now);
            }
        }
    }

    /// Lets the queue skip a track that cannot be played, but not without end.
    fn did_not_start(&mut self, now: Instant) {
        self.failed_starts += 1;
        if self.failed_starts >= MAX_FAILED_STARTS {
            self.fail(NOTHING_STARTS, now);
        } else if let Some(track) = self.track.take() {
            log::info!("soloist: could not start {}", track.uri);
            self.report(EngineEvent::Unavailable { uri: track.uri });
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
