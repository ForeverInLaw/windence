use super::*;
use crate::app::COLLAPSED_SIDEBAR_WIDTH;
use std::time::Duration;

/// Folding the rail keeps the pinned playlists in reach: their covers stay
/// on it, open the same page, and say their names beside the rail.
#[test]
fn the_collapsed_rail_keeps_pinned_playlists_in_reach() {
    let mut fixture = Fixture::new(false);
    let playlist = model::Playlist {
        provider: model::Provider::Spotify,
        source_id: "road".into(),
        name: "Road trip".into(),
        owner: "Mina".into(),
        track_count: 3,
        artwork_url: None,
    };
    fixture.update(|_, cx| {
        services::AppServices::library(cx).update(cx, |library, cx| {
            for event in [
                BackendEvent::LibraryLoaded {
                    generation: 0,
                    liked_tracks: Vec::new(),
                    playlists: vec![playlist],
                },
                BackendEvent::LocalStateLoaded {
                    pins: spotify_gpui_client::pins::Pins::from_uris([
                        "spotify:playlist:road".to_owned()
                    ]),
                    recently_played: Vec::new(),
                    library_index: Default::default(),
                },
            ] {
                library.handle_backend_event(event, 0, cx);
            }
        });
    });
    fixture.update(|window, cx| window.click("sidebar-toggle", cx));
    let pin = ("pinned-item", 0usize);
    // Coming down from another row must not cost the pin its hint.
    fixture.update(|window, cx| window.hover("nav-dj", cx));
    fixture.update(|window, cx| {
        assert!(window.find(pin).bounds().right() <= px(COLLAPSED_SIDEBAR_WIDTH));
        window.hover(pin, cx);
    });
    fixture.cx.advance_clock(Duration::from_millis(600));
    fixture.update(|window, _| {
        let hint = window.find("rail-hint").bounds();
        assert!(hint.left() >= window.find(pin).bounds().right());
    });
    fixture.update(|window, cx| window.click(pin, cx));
    assert_eq!(fixture.route(), Route::Playlist);
    fixture.update(|window, _| assert!(window.try_find("rail-hint").is_none()));
}

/// The keyboard gets the same names as the pointer, and moving on to the
/// next row brings that row's own.
#[test]
fn the_collapsed_rail_names_the_row_the_keyboard_is_on() {
    let mut fixture = Fixture::new(false);
    fixture.update(|window, cx| window.click("sidebar-toggle", cx));
    let mut tops = Vec::new();
    for row in ["nav-library", "nav-playlist"] {
        fixture.tab_to(row);
        fixture.cx.advance_clock(Duration::from_millis(600));
        tops.push(fixture.update(|window, _| {
            let hint = window.find("rail-hint").bounds();
            assert!(hint.left() >= window.find(row).bounds().right());
            hint.top()
        }));
    }
    assert!(tops[1] > tops[0]);
    fixture.tab_to("queue-toggle");
    fixture.cx.advance_clock(Duration::from_millis(600));
    fixture.update(|window, _| assert!(window.try_find("rail-hint").is_none()));
}
