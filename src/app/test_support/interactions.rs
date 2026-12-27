#[path = "library_search.rs"]
mod library_search;
#[path = "liked_search.rs"]
mod liked_search;
#[path = "playlist_search.rs"]
mod playlist_search;
#[path = "rail.rs"]
mod rail;
#[path = "rows.rs"]
mod rows;
#[path = "soloist_setup.rs"]
mod soloist_setup;

use super::test_support::{BackendProbe, initialize, settle, track, workspace_collapsed};
use crate::app::{
    NoticeSeverity, PROGRESS_SLIDER_WIDTH, Route, Workspace, appearance, assets,
    compact_progress_slider_width, onboarding, services, uses_compact_player_layout, windows,
};
use gpui_kit::InputEvent as _;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    App, AppContext as _, HeadlessAppContext, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, NoopTextSystem, WeakEntity, Window, WindowHandle, point, px,
    size,
};
use spotify_gpui_client::backend::{BackendCommand, BackendEvent};
use spotify_gpui_client::model;
use spotify_gpui_client::storage::ThemePreference;
use std::sync::Arc;

pub(super) struct Fixture {
    cx: HeadlessAppContext,
    window: WindowHandle<Root>,
    pub(super) workspace: Option<WeakEntity<Workspace>>,
    backend: BackendProbe,
}

/// The "secondary" modifier the bindings parse from, per platform: cmd on
/// macOS, ctrl elsewhere. Every test that presses a secondary shortcut
/// sends the same string a real keyboard would.
#[cfg(target_os = "macos")]
const SECONDARY_K: &str = "cmd-k";
#[cfg(not(target_os = "macos"))]
const SECONDARY_K: &str = "ctrl-k";
#[cfg(target_os = "macos")]
const SECONDARY_A: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SECONDARY_A: &str = "ctrl-a";
#[cfg(target_os = "macos")]
const SECONDARY_F: &str = "cmd-f";
#[cfg(not(target_os = "macos"))]
const SECONDARY_F: &str = "ctrl-f";

impl Fixture {
    pub(super) fn new(settings: bool) -> Self {
        let cx = HeadlessAppContext::with_asset_source(
            Arc::new(NoopTextSystem),
            Arc::new(assets::AppAssets),
        );
        Self::with_context(cx, settings, ThemePreference::Dark)
    }

    pub(super) fn with_context(
        cx: HeadlessAppContext,
        settings: bool,
        theme: ThemePreference,
    ) -> Self {
        Self::with_layout(cx, settings, theme, 1280., false)
    }

    pub(super) fn with_layout(
        mut cx: HeadlessAppContext,
        settings: bool,
        theme: ThemePreference,
        width: f32,
        collapsed: bool,
    ) -> Self {
        let backend = cx.update(|cx| initialize(cx, theme));
        let (window, workspace) = workspace_collapsed(&mut cx, width, 820., collapsed);
        if settings {
            cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.open_settings(cx)));
        }
        settle(&mut cx, window.into());
        Self {
            cx,
            window,
            workspace: Some(workspace.downgrade()),
            backend,
        }
    }

    pub(super) fn sign_in(connecting: bool) -> Self {
        let mut cx = HeadlessAppContext::with_asset_source(
            Arc::new(NoopTextSystem),
            Arc::new(assets::AppAssets),
        );
        let backend = cx.update(|cx| {
            let backend = initialize(cx, ThemePreference::Light);
            services::AppServices::session(cx).update(cx, |session, cx| {
                session.handle_backend_event(
                    BackendEvent::SpotifyConfigured {
                        generation: 0,
                        client_id: "0123456789abcdef0123456789abcdef".into(),
                        source: spotify_gpui_client::spotify::ClientIdSource::Environment,
                    },
                    cx,
                );
                session.handle_backend_event(BackendEvent::AuthorizationRequired, cx);
                if connecting {
                    session.set_connecting(cx);
                }
            });
            backend
        });
        let window = cx
            .open_window(size(px(1280.), px(820.)), |window, cx| {
                appearance::Appearance::attach(window, cx);
                let onboarding = cx.new(|cx| onboarding::Onboarding::new(window, cx));
                cx.new(|cx| Root::new(onboarding, window, cx))
            })
            .expect("sign-in window");
        settle(&mut cx, window.into());
        Self {
            cx,
            window,
            workspace: None,
            backend,
        }
    }

    fn route(&mut self) -> Route {
        let workspace = self.workspace.clone().expect("workspace fixture");
        self.update(|_, cx| {
            workspace
                .upgrade()
                .expect("live workspace")
                .read(cx)
                .router
                .route()
        })
    }

    fn clear_account(&mut self) {
        let workspace = self.workspace.clone().expect("workspace fixture");
        self.update(|window, cx| {
            workspace
                .upgrade()
                .expect("live workspace")
                .update(cx, |workspace, cx| workspace.clear_account_data(window, cx));
        });
    }

    /// Opens a page's heading search, through its magnifier when it is
    /// folded, and checks that the field fits a window `width` wide.
    fn open_heading_search(&mut self, input: &'static str, magnifier: &'static str, width: f32) {
        let folded = self.update(|window, _| window.try_find(magnifier).is_some());
        if folded {
            self.update(|window, cx| window.click(magnifier, cx));
        }
        self.update(|window, _| {
            let input = window.find(input);
            let field = input.bounds();
            assert!(field.size.width > px(100.), "field too narrow at {width}");
            assert!(field.right() <= px(width - 32.), "field clipped at {width}");
            assert_eq!(input.focused(), Some(folded), "focus at {width}");
        });
    }

    fn play(&mut self, current: model::Track) {
        self.update(|_, cx| {
            services::AppServices::player(cx).update(cx, |player, cx| {
                player.handle_backend_event(
                    BackendEvent::PlaybackSnapshotLoaded {
                        current,
                        next: vec![track(1)],
                        injected: vec![false; 2],
                        position_ms: 0,
                    },
                    cx,
                );
            });
        });
    }

    pub(super) fn tab_to(&mut self, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        for _ in 0..128 {
            if self.update(|window, _| window.find(id.clone()).focused() == Some(true)) {
                return;
            }
            self.press("tab");
        }
        panic!("Tab never reached {id:?}");
    }

    fn requested_artist(&mut self) -> String {
        match self.backend.commands.try_recv().expect("artist request") {
            BackendCommand::LoadArtist { source_id, .. } => source_id,
            other => panic!("expected an artist request, got {other:?}"),
        }
    }

    fn playback_event(&mut self, event: BackendEvent) {
        self.update(|_, cx| {
            services::AppServices::player(cx).update(cx, |player, cx| {
                player.handle_backend_event(event, cx);
            });
        });
    }

    fn seek(&mut self, position_ms: u32) -> u64 {
        self.update(|_, cx| {
            services::AppServices::player(cx).update(cx, |player, cx| player.seek(position_ms, cx))
        });
        match self.backend.commands.try_recv().expect("seek request") {
            BackendCommand::Seek {
                position_ms: requested,
                request_id,
            } => {
                assert_eq!(requested, position_ms);
                request_id
            }
            other => panic!("expected seek request, got {other:?}"),
        }
    }

    fn history_entry(&mut self) -> model::Track {
        match self.backend.commands.try_recv().expect("history entry") {
            BackendCommand::MarkPlayed(played) => played,
            other => panic!("expected a history entry, got {other:?}"),
        }
    }

    fn fill_command_queue(&mut self) -> usize {
        self.update(|_, cx| {
            let backend = services::AppServices::backend(cx);
            let mut filled = 0;
            while backend.send(BackendCommand::Pause) {
                filled += 1;
            }
            assert!(filled > 0, "the real bounded command channel must be full");
            filled
        })
    }

    fn drain_filled_commands(&mut self, filled: usize) {
        for _ in 0..filled {
            assert!(matches!(
                self.backend.commands.try_recv(),
                Ok(BackendCommand::Pause)
            ));
        }
        self.update(|_, _| {});
    }

    fn start_track(&mut self, current: model::Track) {
        self.playback_event(BackendEvent::PlaybackContext {
            current,
            next: vec![track(1)],
            injected: vec![false; 2],
            new_play: true,
        });
    }

    fn requested_album(&mut self) -> String {
        match self.backend.commands.try_recv().expect("album request") {
            BackendCommand::LoadAlbum { source_id, .. } => source_id,
            other => panic!("expected an album request, got {other:?}"),
        }
    }

    pub(super) fn update<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = self
            .cx
            .update_window(self.window.into(), |_, window, cx| f(window, cx))
            .expect("fixture window");
        settle(&mut self.cx, self.window.into());
        result
    }

    pub(super) fn no_commands(&mut self) {
        assert!(matches!(
            self.backend.commands.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
    }

    pub(super) fn press(&mut self, key: &str) {
        self.update(|window, cx| {
            let keystroke = Keystroke::parse(key).expect("fixture key");
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        });
    }

    fn begin_scrub(&mut self) -> gpui_kit::Point<gpui_kit::Pixels> {
        let position = self.update(|window, _| window.find("progress-slider").bounds().center());
        self.update(|window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
        });
        position
    }

    fn move_scrub(&mut self, position: gpui_kit::Point<gpui_kit::Pixels>) {
        self.update(|window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
        });
    }

    fn release_scrub(&mut self, position: gpui_kit::Point<gpui_kit::Pixels>) {
        self.update(|window, cx| {
            window.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
        });
    }
}

fn artist_ref(name: &str, source_id: &str) -> model::ArtistRef {
    model::ArtistRef {
        name: name.into(),
        source_id: Some(source_id.into()),
        spotify_uri: Some(format!("spotify:artist:{source_id}")),
    }
}

/// A track Spotify fully described, with two credited artists and an album.
fn credited_track() -> model::Track {
    let mut track = track(0);
    track.artist = "Frankie Valli, The Four Seasons".into();
    track.artists = vec![
        artist_ref("Frankie Valli", "artist-valli"),
        artist_ref("The Four Seasons", "artist-seasons"),
    ];
    track.album_ref = Some(model::AlbumRef {
        name: "Grease".into(),
        source_id: Some("album-grease".into()),
        spotify_uri: Some("spotify:album:album-grease".into()),
        artwork_url: None,
    });
    track
}

#[test]
fn listening_history_waits_until_the_loaded_track_plays() {
    let mut fixture = Fixture::new(false);
    fixture.start_track(track(0));
    fixture.no_commands();

    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });

    assert_eq!(fixture.history_entry(), track(0));
    fixture.no_commands();
}

#[test]
fn confirmed_history_survives_a_full_backend_queue_without_another_playing_event() {
    let mut fixture = Fixture::new(false);
    fixture.start_track(track(0));
    let filled = fixture.fill_command_queue();

    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.drain_filled_commands(filled);

    assert_eq!(fixture.history_entry(), track(0));
    fixture.no_commands();
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.no_commands();
}

#[test]
fn blocked_history_keeps_confirmed_tracks_through_context_end_and_fresh_replays() {
    let mut fixture = Fixture::new(false);
    fixture.start_track(track(0));
    let filled = fixture.fill_command_queue();
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });

    fixture.start_track(track(1));
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(1).spotify_uri.unwrap(),
    });
    // A fresh play of the same URI is distinct; its queue edit and repeated
    // Playing confirmation are not additional listens.
    fixture.start_track(track(1));
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(1).spotify_uri.unwrap(),
    });
    fixture.playback_event(BackendEvent::PlaybackContext {
        current: track(1),
        next: vec![track(2)],
        injected: vec![false; 2],
        new_play: false,
    });
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(1).spotify_uri.unwrap(),
    });
    fixture.playback_event(BackendEvent::QueueEnded);
    fixture.update(|_, cx| {
        services::AppServices::player(cx).update(cx, |player, cx| player.clear(cx));
    });
    fixture.drain_filled_commands(filled);

    assert_eq!(
        [
            fixture.history_entry(),
            fixture.history_entry(),
            fixture.history_entry(),
        ],
        [track(0), track(1), track(1)],
    );
    fixture.no_commands();
}

#[test]
fn starting_the_same_song_again_refreshes_its_history() {
    let mut fixture = Fixture::new(false);
    let playing = || BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    };
    fixture.start_track(track(0));
    fixture.playback_event(playing());
    assert_eq!(fixture.history_entry(), track(0));

    fixture.playback_event(BackendEvent::PlaybackContext {
        current: track(0),
        next: vec![track(1)],
        injected: vec![false; 2],
        new_play: true,
    });
    fixture.no_commands();
    fixture.playback_event(playing());

    assert_eq!(fixture.history_entry(), track(0));
    fixture.no_commands();
}

#[test]
fn a_paused_restore_waits_for_resume_before_recording_history() {
    let mut fixture = Fixture::new(false);
    let playing = || BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    };
    fixture.playback_event(BackendEvent::PlaybackReconnecting);
    fixture.playback_event(BackendEvent::PlaybackReconnected);
    let request_id = match fixture
        .backend
        .commands
        .try_recv()
        .expect("restore request")
    {
        BackendCommand::RestorePlayback {
            request_id,
            playing: false,
            ..
        } => request_id,
        other => panic!("expected restore request, got {other:?}"),
    };
    fixture.playback_event(playing());
    fixture.no_commands();

    fixture.playback_event(BackendEvent::PlaybackRestored {
        request_id,
        position_ms: 60_000,
        playing: false,
    });
    fixture.playback_event(playing());
    fixture.no_commands();

    fixture.update(|_, cx| {
        services::AppServices::player(cx).update(cx, |player, cx| player.toggle(cx));
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Resume)
    ));
    fixture.playback_event(playing());
    assert_eq!(fixture.history_entry(), track(0));
    fixture.no_commands();
}

#[test]
fn unavailable_tracks_stay_out_of_history_and_successful_autoskips_are_recorded() {
    for station in [false, true] {
        let mut fixture = Fixture::new(false);
        fixture.playback_event(BackendEvent::StationChanged(station));
        fixture.start_track(track(0));
        fixture.no_commands();
        fixture.playback_event(BackendEvent::TrackFailed {
            spotify_uri: track(0).spotify_uri.unwrap(),
            error: "Spotify cannot play this track".into(),
        });
        fixture.playback_event(BackendEvent::Playing {
            spotify_uri: track(0).spotify_uri.unwrap(),
        });
        fixture.no_commands();

        fixture.start_track(track(1));
        fixture.playback_event(BackendEvent::Playing {
            spotify_uri: track(0).spotify_uri.unwrap(),
        });
        fixture.no_commands();
        fixture.playback_event(BackendEvent::Playing {
            spotify_uri: track(1).spotify_uri.unwrap(),
        });
        assert_eq!(fixture.history_entry(), track(1));
        fixture.no_commands();
    }
}

#[test]
fn music_resumed_on_another_device_shows_as_playing_here() {
    let mut fixture = Fixture::new(false);
    let spotify_uri = track(0).spotify_uri.unwrap();
    fixture.start_track(track(0));
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: spotify_uri.clone(),
    });
    fixture.playback_event(BackendEvent::Paused {
        spotify_uri: spotify_uri.clone(),
    });
    fixture.update(|_, cx| assert!(!services::AppServices::player(cx).read(cx).playing()));
    fixture.playback_event(BackendEvent::Resumed { spotify_uri });
    fixture.update(|_, cx| assert!(services::AppServices::player(cx).read(cx).playing()));
}

#[test]
fn pause_resume_reconnect_and_queue_edits_keep_one_history_entry_per_play() {
    let mut fixture = Fixture::new(false);
    let playing = || BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    };
    fixture.start_track(track(0));
    fixture.playback_event(playing());
    assert_eq!(fixture.history_entry(), track(0));
    fixture.playback_event(playing());
    fixture.no_commands();

    fixture.playback_event(BackendEvent::Paused {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.update(|_, cx| {
        services::AppServices::player(cx).update(cx, |player, cx| player.toggle(cx));
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Resume)
    ));
    fixture.playback_event(playing());
    fixture.no_commands();

    fixture.playback_event(BackendEvent::PlaybackReconnecting);
    fixture.playback_event(BackendEvent::PlaybackReconnected);
    let request_id = match fixture
        .backend
        .commands
        .try_recv()
        .expect("restore request")
    {
        BackendCommand::RestorePlayback {
            request_id,
            playing: true,
            ..
        } => request_id,
        other => panic!("expected restore request, got {other:?}"),
    };
    fixture.playback_event(playing());
    fixture.no_commands();
    fixture.playback_event(BackendEvent::PlaybackRestored {
        request_id,
        position_ms: 0,
        playing: true,
    });
    fixture.playback_event(BackendEvent::PlaybackContext {
        current: track(0),
        next: vec![track(2), track(1)],
        injected: vec![false; 3],
        new_play: false,
    });
    fixture.playback_event(playing());
    fixture.no_commands();
}

#[test]
fn search_shortcut_focuses_input_and_enter_submits_text_without_toggling_playback() {
    let mut fixture = Fixture::new(false);
    fixture.no_commands();
    // The "secondary" modifier parses from the same string a real keyboard
    // sends, so the shortcut focuses the search input on every platform.
    fixture.update(|window, cx| window.press(SECONDARY_K, cx));
    fixture.update(|window, cx| {
        assert_eq!(window.find("search-input").focused(), Some(true));
        window.input("Blue", cx);
        window.press("space", cx);
        window.input("Train", cx);
        assert_eq!(window.find("search-input").value(), Some("Blue Train"));
    });
    fixture.no_commands();
    fixture.update(|window, cx| window.press("enter", cx));
    match fixture.backend.commands.try_recv().expect("search command") {
        BackendCommand::SearchCatalog { query, .. } => assert_eq!(query, "Blue Train"),
        command => panic!("unexpected command: {command:?}"),
    }
    fixture.no_commands();
    fixture.update(|_, cx| assert!(!services::AppServices::player(cx).read(cx).playing()));
}

#[test]
fn player_bar_opens_each_credited_artist_and_the_album_separately() {
    let mut fixture = Fixture::new(false);
    fixture.play(credited_track());
    fixture.no_commands();

    fixture.update(|window, cx| window.click(("player-artist", 1usize), cx));
    assert_eq!(fixture.requested_artist(), "artist-seasons");
    assert_eq!(fixture.route(), Route::Artist);

    fixture.update(|window, cx| window.click(("player-artist", 0usize), cx));
    assert_eq!(fixture.requested_artist(), "artist-valli");
    assert_eq!(fixture.route(), Route::Artist);

    fixture.update(|window, cx| window.click("player-artwork", cx));
    assert_eq!(fixture.requested_album(), "album-grease");
    assert_eq!(fixture.route(), Route::Album);

    // Dropping the album reply above failed that load, so the title retries it.
    fixture.update(|window, cx| window.click("player-title", cx));
    assert_eq!(fixture.requested_album(), "album-grease");
    assert_eq!(fixture.route(), Route::Album);
    fixture.no_commands();
}

#[test]
fn player_bar_title_opens_the_album_from_the_keyboard() {
    let mut fixture = Fixture::new(false);
    fixture.play(credited_track());
    fixture.press(SECONDARY_K);
    assert_eq!(fixture.route(), Route::Search);

    fixture.tab_to("player-title");
    fixture.update(|window, _| {
        let title = window.find("player-title");
        assert_eq!(title.focused(), Some(true));
        assert_eq!(title.role(), Some(gpui_kit::Role::Link));
    });
    fixture.press("enter");
    assert_eq!(fixture.requested_album(), "album-grease");
    assert_eq!(fixture.route(), Route::Album);
    fixture.no_commands();
}

#[test]
fn player_bar_credits_without_references_stay_plain() {
    let mut fixture = Fixture::new(false);
    fixture.update(|window, _| {
        assert!(window.try_find("player-artwork").is_none());
        assert!(window.try_find("player-title").is_none());
        assert!(window.try_find(("player-artist", 0usize)).is_none());
    });
    fixture.no_commands();
}

#[test]
fn space_opens_the_focused_title_link_without_toggling_playback() {
    let mut fixture = Fixture::new(false);
    fixture.play(credited_track());
    fixture.tab_to("player-title");
    fixture.press("space");
    assert_eq!(fixture.requested_album(), "album-grease");
    assert_eq!(fixture.route(), Route::Album);
    fixture.no_commands();
}

#[test]
fn client_id_validation_keeps_focus_and_only_submits_valid_input() {
    let mut cx = HeadlessAppContext::with_asset_source(
        Arc::new(NoopTextSystem),
        Arc::new(assets::AppAssets),
    );
    let backend = cx.update(|cx| {
        let backend = initialize(cx, ThemePreference::Light);
        services::AppServices::session(cx).update(cx, |session, cx| {
            session.handle_backend_event(BackendEvent::SetupRequired, cx);
        });
        backend
    });
    let window = cx
        .open_window(size(px(1280.), px(820.)), |window, cx| {
            appearance::Appearance::attach(window, cx);
            let onboarding = cx.new(|cx| onboarding::Onboarding::new(window, cx));
            cx.new(|cx| Root::new(onboarding, window, cx))
        })
        .expect("setup window");
    settle(&mut cx, window.into());
    let mut fixture = Fixture {
        cx,
        window,
        workspace: None,
        backend,
    };
    fixture.update(|window, cx| {
        window.click("client-id-input", cx);
        window.input("not-a-client-id", cx);
    });
    // The submit button runs the same validation the Enter path does.
    fixture.update(|window, cx| window.click("save-spotify-client-id", cx));
    fixture.no_commands();
    fixture.update(|window, cx| {
        assert_eq!(
            window.find("client-id-input").focused(),
            Some(true),
            "an invalid Client ID must keep the field focused"
        );
        assert_eq!(
            window.find("client-id-input").value(),
            Some("not-a-client-id")
        );
        assert!(
            services::AppServices::session(cx)
                .read(cx)
                .setup_error()
                .is_some()
        );
        window.click("client-id-input", cx);
        window.press(SECONDARY_A, cx);
        window.input("0123456789abcdef0123456789abcdef", cx);
    });
    fixture.update(|window, cx| {
        assert!(
            services::AppServices::session(cx)
                .read(cx)
                .setup_error()
                .is_none()
        );
        window.click("save-spotify-client-id", cx);
    });
    match fixture
        .backend
        .commands
        .try_recv()
        .expect("configuration command")
    {
        BackendCommand::ConfigureSpotify { client_id, .. } => {
            assert_eq!(client_id, "0123456789abcdef0123456789abcdef");
        }
        command => panic!("unexpected command: {command:?}"),
    }
    fixture.no_commands();
}

#[test]
fn queue_toggle_and_close_button_control_the_panel_without_backend_commands() {
    let mut fixture = Fixture::new(false);
    fixture.update(|window, cx| {
        assert!(window.try_find("close-queue").is_none());
        window.click("queue-toggle", cx);
    });
    fixture.update(|window, cx| {
        assert!(window.find("close-queue").visible());
        window.click("queue-toggle", cx);
    });
    fixture.update(|window, cx| {
        assert!(window.try_find("close-queue").is_none());
        window.click("queue-toggle", cx);
    });
    fixture.update(|window, cx| window.click("close-queue", cx));
    fixture.update(|window, _| assert!(window.try_find("close-queue").is_none()));
    fixture.no_commands();
}

#[test]
fn long_album_names_leave_date_added_visible_until_the_narrowest_tier() {
    let mut fixture = Fixture::new(false);
    for album in [
        "Short album".to_owned(),
        "A very long album name ".repeat(30),
    ] {
        fixture.update(|_, cx| {
            let mut current = track(0);
            current.album = album;
            services::AppServices::library(cx).update(cx, |library, cx| {
                library.handle_backend_event(
                    BackendEvent::LibraryLoaded {
                        generation: 0,
                        liked_tracks: vec![model::ListedTrack {
                            track: current,
                            added_at: Some(chrono::Utc::now()),
                        }],
                        playlists: Vec::new(),
                    },
                    0,
                    cx,
                );
            });
        });
        for width in [1920., 1280., 1112., 1111., 960., 959., 928., 927., 1280.] {
            fixture.update(|window, cx| {
                window.resize(size(px(width), px(820.)));
                window.bounds_changed(cx);
            });
            fixture.update(|window, _| {
                let date = window.try_find(("track-date-added", 0usize));
                let album = window.try_find(("track-album", 0usize));
                assert_eq!(date.is_some(), width >= 928., "Date added at width {width}");
                assert_eq!(album.is_some(), width >= 1112., "Album at width {width}");
                assert_eq!(window.try_find("sort-date-added").is_some(), date.is_some());
                if let Some(date) = date {
                    let row = window.find(("spotify-track", 0usize)).bounds();
                    let date = date.bounds();
                    assert_eq!(date.size.width, px(110.));
                    assert!(date.left() >= row.left() && date.right() <= row.right());
                    if let Some(album) = album {
                        let album = album.bounds();
                        assert!(album.size.width <= px(320.), "Album must truncate earlier");
                        assert!(
                            album.right() <= date.left(),
                            "Album must not cover Date added"
                        );
                    }
                }
            });
        }
    }
    fixture.no_commands();
}

#[test]
fn duplicate_track_actions_preserve_row_index_and_liked_does_not_start_playback() {
    let mut fixture = Fixture::new(false);
    // Our port carries no favorites list: the liked list itself carries the
    // liked state, so every rendered row starts liked and a heart click
    // unlikes it. Unlike the duplicated track(1) first: `set_liked` drops
    // every entry with that source id, collapsing both duplicates out of
    // the list, so the row's identity is proven by what the unlike names —
    // and the heart click must never toggle playback.
    fixture.update(|window, cx| window.hover(("spotify-track", 2usize), cx));
    fixture.update(|window, cx| window.click(("spotify-liked", 2usize), cx));
    match fixture.backend.commands.try_recv().expect("liked command") {
        BackendCommand::SetLiked {
            track: unliked,
            liked,
        } => {
            assert_eq!(unliked.source_id, track(1).source_id);
            assert!(!liked);
        }
        command => panic!("unexpected command: {command:?}"),
    }
    fixture.no_commands();
    fixture.update(|_, cx| {
        assert!(!services::AppServices::player(cx).read(cx).playing());
    });
    // The collection arrives again with both duplicates, and the play
    // command started from the row menu preserves the displayed index.
    fixture.update(|_, cx| {
        services::AppServices::library(cx).update(cx, |library, cx| {
            library.handle_backend_event(
                BackendEvent::LibraryLoaded {
                    generation: 0,
                    liked_tracks: vec![
                        model::ListedTrack::undated(track(0)),
                        model::ListedTrack::undated(track(1)),
                        model::ListedTrack::undated(track(1)),
                        model::ListedTrack::undated(track(2)),
                    ],
                    playlists: Vec::new(),
                },
                0,
                cx,
            );
        });
    });
    fixture.update(|window, cx| window.hover(("spotify-track", 2usize), cx));
    fixture.update(|window, cx| window.click(("track-actions", 2usize), cx));
    fixture.update(|window, cx| {
        assert!(window.try_find(("track-menu-play", 1usize)).is_none());
        window.click(("track-menu-play", 2usize), cx);
    });
    match fixture.backend.commands.try_recv().expect("play command") {
        BackendCommand::PlayContext { tracks, index, .. } => {
            assert_eq!(index, 2);
            assert_eq!(tracks.len(), 4);
            assert_eq!(tracks[1].source_id, tracks[2].source_id);
            assert_eq!(tracks[index].source_id, track(1).source_id);
        }
        command => panic!("unexpected command: {command:?}"),
    }
    fixture.no_commands();
}

/// The window sizes and rail states the interface has to survive. Widths
/// sit at the tier boundaries: the window minimum (720) and the
/// compact-content window boundary (960), each with the rail expanded and
/// collapsed, plus the default 1280 window in the full player tier.
///
/// The compact bar's fixed parts (paddings, clusters, transport, and the
/// right cluster with the volume slider) sum to `COMPACT_BAR_FIXED_WIDTH`;
/// the floor adds the slider minimum on top, so the timeline only folds on
/// the narrowest compact contents. Wider compact contents and the full
/// tier show the slider at the width the tier math grants, and the volume
/// slider shows in both tiers.
const MATRIX: [(f32, bool); 5] = [
    (720., false),
    (720., true),
    (960., false),
    (960., true),
    (1280., false),
];

#[test]
fn window_size_matrix_keeps_the_tiers_and_nothing_clips() {
    for (width, collapsed) in MATRIX {
        let mut cx = HeadlessAppContext::with_asset_source(
            Arc::new(NoopTextSystem),
            Arc::new(assets::AppAssets),
        );
        let backend = cx.update(|cx| initialize(cx, ThemePreference::Light));
        let (window, workspace) = workspace_collapsed(&mut cx, width, 600., collapsed);
        let rail = cx.update(|cx| workspace.read(cx).sidebar.read(cx).target_width());
        let content = width - rail;
        let compact = uses_compact_player_layout(content);
        let mut fixture = Fixture {
            cx,
            window,
            workspace: Some(workspace.downgrade()),
            backend,
        };
        fixture.update(|window, _| {
            // The bar folds the timeline below the floor, so the test does
            // too: `None` means no slider on screen, `Some` its width.
            let slider = window.try_find("progress-slider");
            let expected = if compact {
                compact_progress_slider_width(content)
            } else {
                Some(PROGRESS_SLIDER_WIDTH)
            };
            match (slider.as_ref(), expected) {
                (None, None) => (),
                (Some(slider), Some(expected)) => {
                    assert_eq!(
                        f32::from(slider.bounds().size.width),
                        expected,
                        "the drawn slider at width {width}, collapsed: {collapsed}, content {content}"
                    );
                }
                (None, Some(_)) => panic!(
                    "timeline must show at width {width}, collapsed: {collapsed}, content {content}"
                ),
                (Some(_), None) => panic!(
                    "timeline must fold below the floor at width {width}, collapsed: {collapsed}, content {content}"
                ),
            }
            // Transport keeps working wherever the timeline folded.
            if slider.is_none() {
                let play = window
                    .try_find("play-toggle")
                    .unwrap_or_else(|| panic!("no play button at width {width}"));
                assert!(
                    play.visible(),
                    "play button hidden at width {width}, collapsed: {collapsed}"
                );
            }
            // The volume slider exists in both tiers and, with its
            // cluster, nothing the bar shows may stick out of the window.
            assert!(
                window.try_find("volume-slider").is_some(),
                "the volume slider must show at width {width}, collapsed: {collapsed}"
            );
            for id in ["play-toggle", "queue-toggle", "volume", "volume-slider"] {
                if let Some(control) = window.try_find(id) {
                    let bounds = control.bounds();
                    assert!(
                        bounds.right() <= px(width) && bounds.left() >= px(0.),
                        "{id} clips at width {width}: bounds {bounds:?}",
                    );
                }
            }
        });
        fixture.no_commands();
        // The entity handle goes before the context, or the leak detector
        // reads it as a Workspace left alive across contexts.
        drop(workspace);
    }
}

#[test]
fn volume_uses_the_visible_window_after_maximizing_and_restoring() {
    let mut fixture = Fixture::new(false);
    for width in [1280., 1920., 2560., 1280.] {
        fixture.update(|window, cx| {
            window.resize(size(px(width), px(820.)));
            window.bounds_changed(cx);
        });
        fixture.update(|window, cx| {
            let viewport = window.viewport_size();
            let slider = window.find("volume-slider").bounds();
            let midpoint = slider.center();
            // Windows reports the restore rectangle through window_bounds()
            // even while its drawable viewport is maximized. The headless
            // platform has no maximize state, so keep that rectangle smaller
            // without changing the already painted viewport.
            window.resize(size(px(1280.), viewport.height));
            assert_eq!(window.viewport_size(), viewport);
            window.dispatch_event(
                MouseMoveEvent {
                    position: midpoint,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: midpoint,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(services::AppServices::player(cx).read(cx).volume(), 0.5);
            window.dispatch_event(
                MouseMoveEvent {
                    position: point(slider.left() + slider.size.width / 4., midpoint.y),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(services::AppServices::player(cx).read(cx).volume(), 0.25);
            window.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: midpoint,
                    modifiers: Default::default(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
            window.resize(viewport);
        });
        assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.25);
        fixture.no_commands();
    }
}

#[test]
fn mute_sends_volume_and_restores_the_previous_level() {
    let mut fixture = Fixture::new(false);
    let initial = fixture.update(|_, cx| services::AppServices::player(cx).read(cx).volume());
    fixture.update(|window, cx| window.click("volume", cx));
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.);
    fixture.update(|window, cx| window.click("volume", cx));
    assert_eq!(*fixture.backend.volume.borrow_and_update(), initial);
    fixture.no_commands();
}

/// Every icon-only control names its action for a screen reader. The
/// builders require the label, so these assert what the names say, not
/// that they exist.
#[test]
fn icon_buttons_announce_their_actions_in_human_words() {
    let mut fixture = Fixture::new(false);
    fixture.play(credited_track());
    fixture.update(|window, _| {
        let expected = [
            ("next", "Next track"),
            ("previous", "Previous track"),
            ("volume", "Mute"),
            ("queue-toggle", "Open queue"),
            ("shuffle-toggle", "Turn on shuffle"),
            // The transport button is state-dependent: the fixture starts
            // paused, so it offers to play.
            ("play-toggle", "Play"),
            ("progress-slider", "Playback position"),
            ("volume-slider", "Volume"),
        ];
        for (id, label) in expected {
            assert_eq!(
                window.find(id).label(),
                Some(label),
                "the {id} button must announce itself as {label:?}"
            );
        }
    });
    // The heart follows the state the player bar already knows: the
    // snapshot track starts liked, so the heart offers removal.
    let liked = fixture.update(|_, cx| {
        services::AppServices::library(cx)
            .read(cx)
            .is_liked(&track(0))
    });
    let expected = if liked {
        "Remove from Liked Songs"
    } else {
        "Add to Liked Songs"
    };
    fixture.update(|window, _| {
        assert_eq!(window.find("player-liked").label(), Some(expected));
    });
    // The queue drawer's close button exists only while the drawer is open.
    fixture.update(|window, cx| window.click("queue-toggle", cx));
    fixture.update(|window, _| {
        assert_eq!(window.find("close-queue").label(), Some("Close queue"));
        assert_eq!(window.find("queue-toggle").label(), Some("Close queue"));
    });
    fixture.no_commands();
}

/// The track-row heart and actions button carry their names, and the
/// row heart follows the liked state the row already knows.
#[test]
fn track_row_controls_announce_their_actions() {
    let mut fixture = Fixture::new(false);
    fixture.update(|window, _| {
        assert_eq!(
            window.find(("spotify-liked", 0usize)).label(),
            // The fixture library starts with every rendered row liked.
            Some("Remove from Liked Songs")
        );
        assert_eq!(
            window.find(("track-actions", 0usize)).label(),
            Some("More actions")
        );
    });
    fixture.no_commands();
}

/// At the fixed sign-in window's size, the setup form keeps air between the
/// rail and its own edges: the form column's widest layout plus the rail
/// never reach the window's width.
#[test]
fn sign_in_forms_render_with_headroom_at_the_fixed_size() {
    let mut cx = HeadlessAppContext::with_asset_source(
        Arc::new(NoopTextSystem),
        Arc::new(assets::AppAssets),
    );
    let backend = cx.update(|cx| {
        let backend = initialize(cx, ThemePreference::Light);
        services::AppServices::session(cx).update(cx, |session, cx| {
            session.handle_backend_event(BackendEvent::SetupRequired, cx);
        });
        backend
    });
    let window_width = windows::onboarding_window_width();
    let window = cx
        .open_window(size(px(window_width), px(720.)), |window, cx| {
            appearance::Appearance::attach(window, cx);
            let onboarding = cx.new(|cx| onboarding::Onboarding::new(window, cx));
            cx.new(|cx| Root::new(onboarding, window, cx))
        })
        .expect("setup window");
    settle(&mut cx, window.into());
    let mut fixture = Fixture {
        cx,
        window,
        workspace: None,
        backend,
    };
    fixture.update(|window, _| {
        let form = window.find("client-id-input");
        let bounds = form.bounds();
        // The input sits inside the form column: a margin off the rail and
        // off the window's edge on both sides means no edge-to-edge contact.
        assert!(
            bounds.left() >= px(onboarding::ONBOARDING_RAIL_WIDTH + 24.),
            "form starts {:?} from the left; the rail must keep air before it",
            bounds
        );
        assert!(
            bounds.right() <= px(window_width - 24.),
            "form ends {:?}; the window must keep air after it",
            bounds
        );
    });
    fixture.no_commands();
}

/// An overlay control announces its action. The notice banner exists only
/// while a notice is up, so the test raises one the way the workspace
/// itself would, then dismisses it.
#[test]
fn action_notice_dismiss_announces_itself() {
    let mut fixture = Fixture::new(false);
    let workspace = fixture.workspace.clone().expect("workspace fixture");
    fixture.update(|_, cx| {
        workspace
            .upgrade()
            .expect("live workspace")
            .update(cx, |workspace, cx| {
                workspace.show_notice(
                    "Starting track radio…".to_owned(),
                    NoticeSeverity::Confirmation,
                    cx,
                );
            });
    });
    fixture.update(|window, _| {
        assert_eq!(
            window.find("dismiss-action-notice").label(),
            Some("Dismiss")
        );
    });
    fixture.update(|window, cx| window.click("dismiss-action-notice", cx));
    fixture.update(|window, _| assert!(window.try_find("dismiss-action-notice").is_none()));
    fixture.no_commands();
}

#[test]
fn a_cached_library_from_a_superseded_account_is_dropped_without_setting_boot_refreshing() {
    let mut fixture = Fixture::new(false);
    fixture.update(|_, cx| {
        services::AppServices::library(cx).update(cx, |library, cx| {
            library.handle_backend_event(
                BackendEvent::CachedLibrary {
                    // Not the generation the UI is on: the backend stamps
                    // its own account generation on the event, and a cache
                    // from another account must not paint over this one.
                    generation: 1,
                    liked_tracks: Vec::new(),
                    playlists: vec![model::Playlist {
                        provider: model::Provider::Spotify,
                        source_id: "leaked".into(),
                        name: "Leaked".into(),
                        owner: "Other Account".into(),
                        track_count: 3,
                        artwork_url: None,
                    }],
                },
                0,
                cx,
            );
        })
    });
    fixture.update(|_, cx| {
        let library = services::AppServices::library(cx).read(cx);
        // Nothing arrived: no cached rows, and no boot-revalidation banner
        // that a served cache would have set.
        assert!(library.playlist_rows().is_empty());
        assert!(!library.reloading());
    });
    fixture.no_commands();
}

#[test]
fn tab_reaches_both_sliders_with_visible_focus() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    fixture.no_commands();

    fixture.tab_to("progress-slider");
    fixture.update(|window, _| {
        assert!(window.last_input_was_keyboard());
        assert_eq!(window.find("progress-slider").focused(), Some(true));
    });
    fixture.tab_to("volume-slider");
    fixture.update(|window, _| {
        assert_eq!(window.find("volume-slider").focused(), Some(true));
    });
    fixture.no_commands();
}

#[test]
fn progress_slider_keys_seek_at_documented_steps() {
    let mut fixture = Fixture::new(false);
    // track(0) is 240s long; the snapshot leaves playback at 60s.
    fixture.play(track(0));
    fixture.no_commands();

    fixture.tab_to("progress-slider");
    fixture.update(|window, _| {
        assert_eq!(window.find("progress-slider").focused(), Some(true));
    });

    // Left and Right step 5 seconds from wherever playback stands. The
    // snapshot leaves playback at the track's start.
    let seeked = |command| match command {
        BackendCommand::Seek {
            position_ms: position,
            ..
        } => position,
        other => panic!("expected a seek, got {other:?}"),
    };
    fixture.press("left");
    assert_eq!(
        seeked(fixture.backend.commands.try_recv().expect("seek")),
        0,
        "seeking back from the track start clamps to zero"
    );
    fixture.press("right");
    assert_eq!(
        seeked(fixture.backend.commands.try_recv().expect("seek")),
        5_000
    );
    fixture.press("right");
    assert_eq!(
        seeked(fixture.backend.commands.try_recv().expect("seek")),
        10_000
    );
    fixture.press("left");
    assert_eq!(
        seeked(fixture.backend.commands.try_recv().expect("seek")),
        5_000
    );

    // Home and End jump to the track's bounds.
    fixture.press("home");
    assert_eq!(
        seeked(fixture.backend.commands.try_recv().expect("seek")),
        0
    );
    fixture.press("end");
    assert_eq!(
        seeked(fixture.backend.commands.try_recv().expect("seek")),
        track(0).duration_ms
    );
    fixture.no_commands();
}

#[test]
fn volume_slider_keys_step_and_mute() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    let initial = fixture.update(|_, cx| services::AppServices::player(cx).read(cx).volume());
    fixture.no_commands();

    fixture.tab_to("volume-slider");
    fixture.update(|window, _| {
        assert_eq!(window.find("volume-slider").focused(), Some(true));
    });

    // Up and Down step 5 percent, clamped to the 0..=1 range. The player
    // starts at the saved preference level, so Up clamps only at the top.
    for _ in 0..20 {
        fixture.press("up");
    }
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 1.);
    fixture.press("down");
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.95);

    // M mutes and restores, like the pointer control does.
    fixture.press("m");
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.);
    fixture.press("m");
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.95);
    fixture.no_commands();

    // The steps landed on the persisted level the restart reads back.
    fixture.update(|_, cx| {
        let player = services::AppServices::player(cx).read(cx);
        assert_eq!(player.volume(), 0.95);
    });
    assert!(initial > 0. && initial <= 1.);
}

/// The volume slider's keyboard path exists in the compact tier too: at a
/// collapsed-rail 720 window (content 642, below the full tier's
/// breakpoint) the slider renders and answers Up, Down, and M.
#[test]
fn volume_slider_answers_the_keyboard_in_the_compact_tier() {
    let mut cx = HeadlessAppContext::with_asset_source(
        Arc::new(NoopTextSystem),
        Arc::new(assets::AppAssets),
    );
    let backend = cx.update(|cx| initialize(cx, ThemePreference::Dark));
    let (window, workspace) = workspace_collapsed(&mut cx, 720., 600., true);
    // 720 - 78 = 642 content: below the full tier's breakpoint, so the
    // bar runs its compact tier.
    assert!(uses_compact_player_layout(642.));
    let mut fixture = Fixture {
        cx,
        window,
        workspace: Some(workspace.downgrade()),
        backend,
    };
    fixture.play(track(0));
    let initial = fixture.update(|_, cx| services::AppServices::player(cx).read(cx).volume());
    // The saved default level (DEFAULT_VOLUME) the keys step from.
    assert_eq!(initial, 0.72);
    fixture.no_commands();
    fixture.update(|window, _| {
        assert!(
            window.try_find("volume-slider").is_some(),
            "the compact tier must render the volume slider"
        );
    });
    fixture.tab_to("volume-slider");
    // Up steps 5 percent from the saved 0.72, and M mutes and restores.
    fixture.press("up");
    let up = fixture.backend.volume.borrow_and_update().to_owned();
    assert!((up - 0.77).abs() < 1e-6);
    fixture.press("down");
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.72);
    fixture.press("m");
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.);
    fixture.press("m");
    assert_eq!(*fixture.backend.volume.borrow_and_update(), 0.72);
    fixture.no_commands();
    // The entity handle goes before the context, or the leak detector
    // reads it as a Workspace left alive across contexts.
    drop(workspace);
}

#[test]
fn slider_keys_stay_dead_while_an_input_or_the_root_has_focus() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    fixture.no_commands();

    // With focus still on the root (no tab yet), the transport keys do
    // nothing: space toggles playback, the slider keys stay dead.
    fixture.press("space");
    match fixture
        .backend
        .commands
        .try_recv()
        .expect("playback command")
    {
        BackendCommand::Resume => {}
        command => panic!("expected playback to toggle, got {command:?}"),
    }
    for key in ["left", "right", "home", "end", "up", "down", "m"] {
        fixture.press(key);
    }
    fixture.no_commands();

    // Focusing the search input must not hand it the slider keys either.
    fixture.press(SECONDARY_K);
    fixture.update(|window, _| {
        assert_eq!(window.find("search-input").focused(), Some(true));
    });
    for key in ["left", "right", "home", "end", "up", "down", "m"] {
        fixture.press(key);
    }
    fixture.no_commands();
}

#[test]
fn clicking_inside_the_taller_progress_band_still_seeks() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    fixture.no_commands();

    // A click in the lower half of the 20px band, halfway along the track:
    // the full tier's fixed 340px track puts that at half of 240s.
    fixture.update(|window, cx| {
        window.click_at("progress-slider", point(px(170.), px(15.)), cx);
    });
    match fixture.backend.commands.try_recv().expect("seek command") {
        BackendCommand::Seek {
            position_ms: position,
            ..
        } => {
            assert_eq!(
                position, 120_000,
                "a mid-band click must still seek along the drawn track"
            );
        }
        command => panic!("unexpected command: {command:?}"),
    }
    fixture.no_commands();
}

#[test]
fn dragging_progress_previews_without_seeking_until_release() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    let end = fixture.update(|window, _| {
        let bounds = window.find("progress-slider").bounds();
        point(bounds.right() - px(85.), bounds.center().y)
    });
    fixture.begin_scrub();
    fixture.no_commands();
    fixture.move_scrub(end);
    fixture.update(|window, _| {
        assert_eq!(window.find("progress-slider").value(), Some("3:00 of 4:00"));
    });
    fixture.no_commands();
    fixture.release_scrub(end);
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Seek {
            position_ms: 180_000,
            ..
        })
    ));
    fixture.no_commands();
}

#[test]
fn escape_cancels_progress_preview_without_a_seek() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    let position = fixture.begin_scrub();
    fixture.press("escape");
    fixture.release_scrub(position);
    fixture.no_commands();
    fixture.update(|window, _| {
        assert_eq!(window.find("progress-slider").value(), Some("0:00 of 4:00"))
    });
}

#[test]
fn restarting_same_track_cancels_inflight_progress_gesture() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    let position = fixture.begin_scrub();
    fixture.start_track(track(0));
    fixture.release_scrub(position);
    fixture.no_commands();
    fixture.update(|window, _| {
        assert_eq!(window.find("progress-slider").value(), Some("0:00 of 4:00"))
    });
}

#[test]
fn rapid_pause_then_resume_survives_queued_pause_confirmation() {
    let mut fixture = Fixture::new(false);
    fixture.start_track(track(0));
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.history_entry();
    fixture.update(|_, cx| {
        services::AppServices::player(cx).update(cx, |player, cx| {
            player.toggle(cx);
            player.toggle(cx);
        })
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Pause)
    ));
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Resume)
    ));
    fixture.playback_event(BackendEvent::Paused {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.update(|_, cx| {
        let player = services::AppServices::player(cx);
        assert!(player.read(cx).playing());
        assert!(!player.read(cx).loading());
    });
    fixture.no_commands();
}

#[test]
fn delayed_seek_tick_cannot_change_or_save_position() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    fixture.update(|_, cx| {
        services::AppServices::player(cx).update(cx, |player, cx| player.seek(120_000, cx))
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Seek {
            position_ms: 120_000,
            ..
        })
    ));
    fixture
        .cx
        .advance_clock(std::time::Duration::from_millis(2_001));
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: None,
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 10_000,
    });
    fixture.no_commands();
    fixture.update(|window, cx| {
        assert_eq!(window.find("progress-slider").value(), Some("2:00 of 4:00"));
        let player = services::AppServices::player(cx);
        assert_eq!(player.read(cx).position_snapshot(), Some(120_000));
        player.read(cx).save_position();
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 120_000,
            ..
        })
    ));
    fixture.no_commands();
}

#[test]
fn replaying_same_track_drops_position_sampled_before_new_play() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: None,
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 90_000,
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 90_000,
            ..
        })
    ));
    fixture.start_track(track(0));
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: None,
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 90_100,
    });
    fixture.no_commands();
    fixture.update(|window, cx| {
        assert_eq!(window.find("progress-slider").value(), Some("0:00 of 4:00"));
        assert_eq!(
            services::AppServices::player(cx)
                .read(cx)
                .position_snapshot(),
            Some(0)
        );
    });
}

#[test]
fn playback_clock_advances_only_after_playing_confirmation() {
    let mut fixture = Fixture::new(false);
    fixture.start_track(track(0));
    fixture.cx.advance_clock(std::time::Duration::from_secs(1));
    fixture.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("progress-slider").value(), Some("0:00 of 4:00"))
    });
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.history_entry();
    fixture.cx.advance_clock(std::time::Duration::from_secs(1));
    fixture.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("progress-slider").value(), Some("0:01 of 4:00"))
    });
    fixture.no_commands();
}

#[test]
fn close_and_system_position_keep_accepted_reports_when_display_ignores_jitter() {
    let mut fixture = Fixture::new(false);
    fixture.start_track(track(0));
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.history_entry();
    for (elapsed, position_ms) in [(1_000, 1_000), (1_000, 2_100)] {
        fixture
            .cx
            .advance_clock(std::time::Duration::from_millis(elapsed));
        fixture.playback_event(BackendEvent::PositionChanged {
            request_id: None,
            spotify_uri: track(0).spotify_uri.unwrap(),
            position_ms,
        });
    }
    fixture.update(|_, cx| {
        let player = services::AppServices::player(cx);
        let player = player.read(cx);
        assert_eq!(
            player.display_position_ms(cx.background_executor().now()),
            2_000
        );
        assert_eq!(
            player.position_ms(),
            2_100,
            "SMTC receives the latest accepted report"
        );
        assert_eq!(player.position_snapshot(), Some(2_100));
        player.save_position();
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 2_100,
            ..
        })
    ));
    fixture.no_commands();
}

#[test]
fn pause_and_reconnect_keep_latest_accepted_position_against_late_ticks() {
    let mut fixture = Fixture::new(false);
    fixture.start_track(track(0));
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.history_entry();
    let request_id = fixture.seek(60_000);
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: Some(request_id),
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 60_100,
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 60_100,
            ..
        })
    ));
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: Some(request_id),
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 60_150,
    });
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: None,
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 10_000,
    });
    fixture.no_commands();
    fixture.playback_event(BackendEvent::Paused {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 60_150,
            ..
        })
    ));
    fixture.playback_event(BackendEvent::PlaybackReconnecting);
    fixture.playback_event(BackendEvent::PlaybackReconnected);
    let request_id = match fixture
        .backend
        .commands
        .try_recv()
        .expect("restore request")
    {
        BackendCommand::RestorePlayback {
            request_id,
            position_ms: 60_150,
            playing: false,
        } => request_id,
        other => panic!("expected paused restore, got {other:?}"),
    };
    fixture.playback_event(BackendEvent::PlaybackRestored {
        request_id,
        position_ms: 60_150,
        playing: false,
    });
    fixture
        .cx
        .advance_clock(std::time::Duration::from_millis(2_001));
    // Backend Playing maps to this position report before its state event.
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: None,
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 10_000,
    });
    fixture.playback_event(BackendEvent::Playing {
        spotify_uri: track(0).spotify_uri.unwrap(),
    });
    fixture.no_commands();
    fixture.cx.advance_clock(std::time::Duration::from_secs(1));
    fixture.update(|_, cx| {
        let player = services::AppServices::player(cx);
        assert!(!player.read(cx).playing());
        assert_eq!(
            player
                .read(cx)
                .display_position_ms(cx.background_executor().now()),
            60_150
        );
    });
    fixture.playback_event(BackendEvent::PlaybackReconnecting);
    fixture.playback_event(BackendEvent::PlaybackReconnected);
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::RestorePlayback {
            position_ms: 60_150,
            playing: false,
            ..
        })
    ));
    fixture.no_commands();
}

#[test]
fn unapplied_seek_adopts_fresh_real_position() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    let request_id = fixture.seek(120_000);
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: Some(request_id),
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 10_000,
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 10_000,
            ..
        })
    ));
    fixture.update(|window, cx| {
        assert_eq!(window.find("progress-slider").value(), Some("0:10 of 4:00"));
        assert_eq!(
            services::AppServices::player(cx)
                .read(cx)
                .position_snapshot(),
            Some(10_000)
        );
    });
    fixture.no_commands();
}

#[test]
fn repeated_seeks_accept_only_the_latest_request_and_current_track() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    let first = fixture.seek(60_000);
    let latest = fixture.seek(120_000);
    fixture.cx.advance_clock(std::time::Duration::from_secs(3));
    for (request_id, current, position_ms) in [
        (Some(first), track(0), 60_000),
        (Some(latest), track(1), 180_000),
        (None, track(0), 10_000),
    ] {
        fixture.playback_event(BackendEvent::PositionChanged {
            request_id,
            spotify_uri: current.spotify_uri.unwrap(),
            position_ms,
        });
    }
    fixture.no_commands();
    fixture.update(|_, cx| {
        assert_eq!(
            services::AppServices::player(cx)
                .read(cx)
                .position_snapshot(),
            Some(120_000)
        );
    });
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: Some(latest),
        spotify_uri: track(0).spotify_uri.unwrap(),
        position_ms: 120_200,
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 120_200,
            ..
        })
    ));
    fixture.start_track(track(1));
    fixture.cx.advance_clock(std::time::Duration::from_secs(3));
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: Some(latest),
        spotify_uri: track(1).spotify_uri.unwrap(),
        position_ms: 120_200,
    });
    fixture.no_commands();
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: None,
        spotify_uri: track(1).spotify_uri.unwrap(),
        position_ms: 6_000,
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 6_000,
            ..
        })
    ));
    fixture.no_commands();
}

#[test]
fn a_restore_can_update_the_current_track_without_losing_its_position_source() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    fixture.playback_event(BackendEvent::PlaybackReconnecting);
    fixture.playback_event(BackendEvent::PlaybackReconnected);
    let request_id = match fixture
        .backend
        .commands
        .try_recv()
        .expect("restore request")
    {
        BackendCommand::RestorePlayback { request_id, .. } => request_id,
        other => panic!("expected restore request, got {other:?}"),
    };
    fixture.playback_event(BackendEvent::PlaybackContext {
        current: track(1),
        next: vec![],
        injected: vec![false],
        new_play: false,
    });
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: Some(request_id),
        spotify_uri: track(1).spotify_uri.unwrap(),
        position_ms: 60_200,
    });
    fixture.no_commands();
    fixture.playback_event(BackendEvent::PlaybackRestored {
        request_id,
        position_ms: 60_000,
        playing: false,
    });
    fixture.playback_event(BackendEvent::PositionChanged {
        request_id: Some(request_id),
        spotify_uri: track(1).spotify_uri.unwrap(),
        position_ms: 60_200,
    });
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SavePlaybackPosition {
            position_ms: 60_200,
            ..
        })
    ));
    fixture.update(|_, cx| {
        assert_eq!(
            services::AppServices::player(cx)
                .read(cx)
                .position_snapshot(),
            Some(60_200)
        );
    });
    fixture.no_commands();
}

#[test]
fn releasing_progress_outside_its_bounds_clamps_and_seeks_once() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    for (right, expected) in [(true, 240_000), (false, 0)] {
        fixture.begin_scrub();
        let end = fixture.update(|window, _| {
            let bounds = window.find("progress-slider").bounds();
            point(
                if right {
                    bounds.right() + px(80.)
                } else {
                    bounds.left() - px(80.)
                },
                bounds.center().y,
            )
        });
        fixture.move_scrub(end);
        fixture.no_commands();
        fixture.release_scrub(end);
        match fixture.backend.commands.try_recv().expect("release seek") {
            BackendCommand::Seek {
                position_ms: position,
                ..
            } => assert_eq!(position, expected),
            other => panic!("expected seek, got {other:?}"),
        }
        fixture.no_commands();
    }
}

#[test]
fn progress_midpoint_stays_correct_across_resize_and_sidebar_tiers() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    for (width, collapsed) in
        MATRIX
            .into_iter()
            .chain([(1136., false), (1135., false), (1280., true)])
    {
        fixture.update(|window, cx| {
            window.resize(size(px(width), px(820.)));
            fixture_workspace(cx).update(cx, |workspace, cx| {
                workspace
                    .sidebar
                    .update(cx, |sidebar, cx| sidebar.set_collapsed(collapsed, cx));
            });
        });
        let shown = fixture.update(|window, cx| {
            let Some(slider) = window.try_find("progress-slider") else {
                return false;
            };
            window.click_at(
                "progress-slider",
                point(slider.bounds().size.width / 2., px(15.)),
                cx,
            );
            true
        });
        if shown {
            match fixture.backend.commands.try_recv().expect("midpoint seek") {
                BackendCommand::Seek {
                    position_ms: position,
                    ..
                } => assert!(
                    position.abs_diff(120_000) <= 1,
                    "{width}, collapsed={collapsed}: {position}"
                ),
                other => panic!("expected seek, got {other:?}"),
            }
        }
        fixture.no_commands();
    }
}

/// Folding the rail on the running window re-derives the tiers without any
/// resize: the sidebar observer pushes the new content width, and the bar
/// follows it in the same frame. At 1280 both rail states sit in the full
/// player tier, whose drawn slider keeps `PROGRESS_SLIDER_WIDTH` and whose
/// centre cluster anchors to the window, so the timeline's geometry holds
/// across the fold while the content column widens around it.
#[test]
fn collapsing_the_rail_folds_the_timeline_without_a_resize() {
    let mut fixture = Fixture::new(false);
    // At 1280 with the rail expanded the full tier shows the timeline at
    // the width the centre box reserves.
    let expanded_slider_width = fixture.update(|window, _| {
        let slider = window
            .try_find("progress-slider")
            .expect("the full tier must show the timeline before the rail folds");
        f32::from(slider.bounds().size.width)
    });
    assert_eq!(
        expanded_slider_width, PROGRESS_SLIDER_WIDTH,
        "the full tier's drawn slider keeps the width the centre box reserves"
    );
    fixture.update(|_, cx| {
        fixture_workspace(cx).update(cx, |workspace, cx| {
            workspace
                .sidebar
                .update(cx, |sidebar, cx| sidebar.set_collapsed(true, cx));
        });
    });
    fixture.update(|window, _| {
        // The fold left the content in the same tier, so the drawn slider
        // keeps its width and stays inside the window.
        let slider = window
            .try_find("progress-slider")
            .expect("the timeline must survive the fold here");
        let collapsed_slider = f32::from(slider.bounds().size.width);
        assert_eq!(
            collapsed_slider, PROGRESS_SLIDER_WIDTH,
            "the full tier's slider must keep its width across the fold"
        );
        let bounds = slider.bounds();
        assert!(
            bounds.right() <= px(1280.) && bounds.left() >= px(0.),
            "the timeline clips after the fold: bounds {bounds:?}"
        );
        let play = window.find("play-toggle");
        assert!(play.visible(), "the transport must survive the fold");
    });
    fixture.no_commands();
}

/// The fixture's workspace entity, through the weak handle the fixture
/// holds.
fn fixture_workspace(cx: &mut App) -> gpui_kit::Entity<Workspace> {
    // The test keeps one workspace alive in this context; reach it through
    // the services root the workspace registers at construction.
    services::AppServices::root_workspace(cx).expect("fixture workspace")
}

#[test]
fn space_activates_next_once_without_toggling_playback() {
    let mut fixture = Fixture::new(false);
    fixture.play(track(0));
    fixture.no_commands();
    fixture.tab_to("next");
    fixture.press("space");
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Next)
    ));
    fixture.no_commands();
}

#[test]
fn keyboard_opens_row_actions_without_starting_the_track() {
    let mut fixture = Fixture::new(false);
    fixture.tab_to(("track-actions", 0usize));
    fixture.press("enter");
    fixture.update(|window, _| assert!(window.find(("track-menu-play", 0usize)).visible()));
    fixture.no_commands();
}

#[test]
fn tab_skips_disabled_track_menu_items() {
    let mut fixture = Fixture::new(false);
    fixture.tab_to(("track-actions", 0usize));
    fixture.press("enter");
    fixture.tab_to(("track-menu-next", 0usize));
    for _ in 0..64 {
        fixture.press("tab");
        fixture.update(|window, _| {
            assert_ne!(
                window.find(("track-menu-play", 0usize)).focused(),
                Some(true)
            );
        });
    }
    fixture.no_commands();
}

#[test]
fn tab_reaches_the_sign_in_button_without_a_pointer_click() {
    let mut fixture = Fixture::sign_in(false);
    fixture.tab_to("spotify-login");
    fixture.no_commands();
}

#[test]
fn tab_skips_the_pending_login_button() {
    let mut fixture = Fixture::sign_in(true);
    for _ in 0..32 {
        fixture.press("tab");
        fixture.update(|window, _| {
            assert_ne!(window.find("spotify-login-pending").focused(), Some(true));
        });
    }
    fixture.no_commands();
}

#[test]
fn space_changes_autoplay_without_toggling_playback() {
    let mut fixture = Fixture::new(true);
    fixture.tab_to("settings-autoplay");
    let before = fixture.update(|_, cx| services::AppServices::preferences(cx).autoplay);
    fixture.press("space");
    let after = fixture.update(|_, cx| services::AppServices::preferences(cx).autoplay);
    assert_eq!(after, !before);
    fixture.no_commands();
}

#[test]
fn closing_the_queue_returns_focus_to_its_trigger() {
    let mut fixture = Fixture::new(false);
    fixture.tab_to("queue-toggle");
    fixture.press("enter");
    fixture.tab_to("close-queue");
    fixture.press("space");
    fixture.update(|window, _| {
        assert!(window.try_find("close-queue").is_none());
        assert_eq!(window.find("queue-toggle").focused(), Some(true));
    });
    fixture.no_commands();
}

#[test]
fn keyboard_activates_previous_play_and_shuffle() {
    let mut fixture = Fixture::new(false);
    fixture.update(|_, cx| {
        services::AppServices::player(cx).update(cx, |player, cx| {
            player.handle_backend_event(
                BackendEvent::ShuffleChanged {
                    mode: spotify_gpui_client::shuffle::ShuffleMode::Off,
                    supported: true,
                    smart_supported: true,
                },
                cx,
            );
        });
    });
    fixture.tab_to("previous");
    fixture.press("enter");
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Previous)
    ));
    fixture.no_commands();
    fixture.tab_to("play-toggle");
    fixture.press("space");
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Resume)
    ));
    fixture.no_commands();
    fixture.tab_to("shuffle-toggle");
    fixture.press("enter");
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SetShuffleMode(
            spotify_gpui_client::shuffle::ShuffleMode::Shuffle
        ))
    ));
    fixture.no_commands();
}

#[test]
fn sidebar_and_settings_open_from_the_keyboard() {
    let mut fixture = Fixture::new(false);
    fixture.tab_to("nav-playlist");
    fixture.press("space");
    assert_eq!(fixture.route(), Route::Playlists);
    fixture.no_commands();
    fixture.tab_to("account");
    fixture.press("enter");
    fixture.tab_to("account-settings");
    fixture.press("space");
    assert_eq!(fixture.route(), Route::Settings);
    fixture.tab_to("settings-appearance-light");
    fixture.press("enter");
    fixture.update(|_, cx| {
        assert_eq!(
            appearance::Appearance::preference(cx),
            ThemePreference::Light
        );
    });
    fixture.no_commands();
}

#[test]
fn closing_a_track_menu_keeps_keyboard_navigation_available() {
    let mut fixture = Fixture::new(false);
    fixture.tab_to(("track-actions", 1usize));
    fixture.press("enter");
    fixture.tab_to(("track-menu-next", 1usize));
    fixture.press("space");
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::PlayNext(_))
    ));
    fixture.tab_to("queue-toggle");
    fixture.press("enter");
    fixture.update(|window, _| assert!(window.find("close-queue").visible()));
    fixture.no_commands();
}

#[test]
fn login_pending_keeps_the_remaining_form_controls_reachable() {
    let mut fixture = Fixture::sign_in(false);
    fixture.tab_to("spotify-login");
    fixture.press("space");
    fixture.update(|window, _| assert!(window.find("spotify-login-pending").visible()));
    fixture.tab_to("login-open-spotify-dashboard");
    fixture.no_commands();
}

#[test]
fn a_queue_track_starts_from_the_keyboard_without_a_second_play_command() {
    let mut fixture = Fixture::new(false);
    fixture.tab_to("queue-toggle");
    fixture.press("enter");
    fixture.tab_to(("queue-track", 0usize));
    fixture.press("space");
    match fixture.backend.commands.try_recv().expect("play command") {
        BackendCommand::PlayContext { tracks, index, .. } => {
            assert_eq!(index, 1);
            assert_eq!(tracks[index].source_id, track(1).source_id);
        }
        other => panic!("expected queue playback, got {other:?}"),
    }
    fixture.no_commands();
}

#[test]
fn tab_skips_playback_controls_without_a_live_track() {
    let mut fixture = Fixture::new(false);
    fixture.update(|_, cx| {
        services::AppServices::player(cx).update(cx, |player, cx| {
            player.handle_backend_event(
                BackendEvent::TrackFailed {
                    spotify_uri: track(0).spotify_uri.expect("fixture URI"),
                    error: "unavailable".into(),
                },
                cx,
            );
        });
    });
    for _ in 0..64 {
        fixture.press("tab");
        fixture.update(|window, _| {
            for id in [
                "previous",
                "play-toggle",
                "next",
                "player-liked",
                "shuffle-toggle",
                "progress-slider",
            ] {
                assert_ne!(
                    window.find(id).focused(),
                    Some(true),
                    "{id} must be skipped"
                );
            }
        });
    }
    fixture.no_commands();
}

#[test]
fn a_pointer_press_focuses_the_control_for_keyboard_activation() {
    let mut fixture = Fixture::new(false);
    fixture.update(|window, cx| window.click("next", cx));
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Next)
    ));
    fixture.update(|window, _| assert_eq!(window.find("next").focused(), Some(true)));
    fixture.press("space");
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Next)
    ));
    fixture.no_commands();
}

#[test]
fn a_row_heart_changes_likes_from_the_keyboard_without_starting_playback() {
    let mut fixture = Fixture::new(false);
    fixture.tab_to(("spotify-liked", 2usize));
    fixture.press("space");
    match fixture.backend.commands.try_recv().expect("like command") {
        BackendCommand::SetLiked {
            track: unliked,
            liked,
        } => {
            assert_eq!(unliked.source_id, track(1).source_id);
            assert!(!liked);
        }
        other => panic!("expected a like change, got {other:?}"),
    }
    fixture.no_commands();
}
