use super::*;

/// The playing track's own row pauses and resumes it. A double click, the
/// way other players start a track, must not end in a pause.
#[test]
fn the_playing_row_toggles_playback_once_per_click() {
    let mut fixture = Fixture::new(false);
    let row = ("spotify-track", 0usize);
    fixture.update(|window, cx| window.click(row, cx));
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Resume)
    ));
    fixture.no_commands();
    fixture.update(|window, cx| window.double_click(row, cx));
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::Pause)
    ));
    fixture.no_commands();
}

/// A name in a row leads to its page and leaves the player alone.
#[test]
fn credits_in_a_row_open_their_page_without_playing_the_row() {
    let mut fixture = Fixture::new(false);
    fixture.update(|_, cx| {
        services::AppServices::library(cx).update(cx, |library, cx| {
            library.handle_backend_event(
                BackendEvent::LibraryLoaded {
                    generation: 0,
                    liked_tracks: vec![model::ListedTrack::undated(credited_track())],
                    playlists: Vec::new(),
                },
                0,
                cx,
            );
        });
    });
    let artist = |index: &str| {
        gpui_kit::ElementId::from((
            gpui_kit::ElementId::from(("track-artist", 0usize)),
            gpui_kit::SharedString::from(index.to_owned()),
        ))
    };
    fixture.update(|window, cx| window.click(artist("1"), cx));
    assert_eq!(fixture.requested_artist(), "artist-seasons");
    assert_eq!(fixture.route(), Route::Artist);
    fixture.no_commands();

    fixture.update(|window, cx| window.click("nav-library", cx));
    fixture.update(|window, cx| window.click(("track-album-link", 0usize), cx));
    assert_eq!(fixture.requested_album(), "album-grease");
    assert_eq!(fixture.route(), Route::Album);
    fixture.no_commands();
}
