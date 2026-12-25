use super::*;

fn playlist(source_id: &str, name: &str) -> model::Playlist {
    model::Playlist {
        provider: model::Provider::Spotify,
        source_id: source_id.into(),
        name: name.into(),
        owner: "Cadence Ensemble".into(),
        track_count: 12,
        artwork_url: None,
    }
}

impl Fixture {
    /// Opens the playlist list over a library of three playlists.
    fn open_playlists(&mut self) {
        let workspace = self.workspace.clone().expect("workspace fixture");
        self.update(|_, cx| {
            services::AppServices::library(cx).update(cx, |library, cx| {
                library.handle_backend_event(
                    BackendEvent::LibraryLoaded {
                        generation: 0,
                        liked_tracks: Vec::new(),
                        playlists: vec![
                            playlist("night", "Late night drive"),
                            playlist("moe", "Moë"),
                            playlist("gym", "Gym 2026"),
                        ],
                    },
                    0,
                    cx,
                );
            });
            workspace
                .upgrade()
                .expect("live workspace")
                .update(cx, |workspace, cx| workspace.navigate(Route::Playlists, cx));
        });
    }

    fn playlist_rows(&mut self) -> usize {
        self.update(|window, _| {
            (0..3usize)
                .filter(|index| window.try_find(("spotify-playlist", *index)).is_some())
                .count()
        })
    }
}

#[test]
fn library_search_narrows_the_playlist_list_and_clears_back() {
    let mut fixture = Fixture::new(false);
    fixture.open_playlists();
    assert_eq!(fixture.playlist_rows(), 3);

    fixture.press(SECONDARY_F);
    fixture.update(|window, cx| {
        assert_eq!(
            window.find("playlist-library-search-input").focused(),
            Some(true)
        );
        window.input("moe", cx);
    });
    assert_eq!(fixture.playlist_rows(), 1);

    fixture.update(|window, cx| window.input(" jazz", cx));
    assert_eq!(fixture.playlist_rows(), 0);
    fixture.update(|window, _| assert!(window.find("playlist-library-no-results").visible()));

    fixture.press("escape");
    assert_eq!(fixture.playlist_rows(), 3);
    fixture.update(|window, cx| {
        assert_eq!(
            window.find("playlist-library-search-input").value(),
            Some("")
        );
        window.input("gym", cx);
    });
    assert_eq!(fixture.playlist_rows(), 1);
    fixture.update(|window, cx| {
        window
            .within("playlist-library-search-input")
            .click("clean", cx)
    });
    assert_eq!(fixture.playlist_rows(), 3);
    fixture.no_commands();
}

#[test]
fn changing_accounts_clears_the_library_search() {
    let mut fixture = Fixture::new(false);
    fixture.open_playlists();
    fixture.press(SECONDARY_F);
    fixture.update(|window, cx| window.input("moe", cx));
    assert_eq!(fixture.playlist_rows(), 1);

    let workspace = fixture.workspace.clone().expect("workspace fixture");
    fixture.update(|window, cx| {
        workspace
            .upgrade()
            .expect("live workspace")
            .update(cx, |workspace, cx| workspace.clear_account_data(window, cx));
    });
    fixture.open_playlists();
    fixture.update(|window, _| {
        assert_eq!(
            window.find("playlist-library-search-input").value(),
            Some("")
        );
    });
    assert_eq!(fixture.playlist_rows(), 3);
}

#[test]
fn a_folder_a_search_holds_open_cannot_be_toggled() {
    use spotify_gpui_client::library_index::{EntryKind, IndexEntry, LibraryIndex};
    let mut fixture = Fixture::new(false);
    fixture.open_playlists();
    let entry = |uri: &str, kind, folder: Option<&str>, position| IndexEntry {
        uri: uri.to_owned(),
        kind,
        folder: folder.map(str::to_owned),
        position,
        name: (kind == EntryKind::Folder).then(|| "Moods".to_owned()),
        owner: None,
        track_count: None,
        artwork_url: None,
        added_at: None,
        last_played: None,
    };
    fixture.update(|_, cx| {
        services::AppServices::library(cx).update(cx, |library, cx| {
            library.handle_backend_event(
                BackendEvent::LocalStateLoaded {
                    pins: Default::default(),
                    recently_played: Vec::new(),
                    library_index: LibraryIndex {
                        entries: vec![
                            entry("spotify:folder:moods", EntryKind::Folder, None, 0),
                            entry(
                                "spotify:playlist:moe",
                                EntryKind::Playlist,
                                Some("spotify:folder:moods"),
                                1,
                            ),
                        ],
                    },
                },
                0,
                cx,
            );
        });
    });
    // Closed while browsing: the playlist inside is hidden.
    assert_eq!(fixture.playlist_rows(), 2);

    fixture.press(SECONDARY_F);
    fixture.update(|window, cx| window.input("moe", cx));
    fixture.update(|window, cx| window.click(("playlist-folder", 0usize), cx));
    // Held open, and the click changed nothing.
    assert_eq!(fixture.playlist_rows(), 1);
    fixture.press("escape");
    assert_eq!(fixture.playlist_rows(), 2);
    fixture.no_commands();
}

#[test]
fn library_search_fits_every_tier_and_folds_when_narrow_and_idle() {
    for (width, collapsed) in MATRIX {
        let cx = HeadlessAppContext::with_asset_source(
            Arc::new(NoopTextSystem),
            Arc::new(assets::AppAssets),
        );
        let mut fixture = Fixture::with_layout(cx, false, ThemePreference::Dark, width, collapsed);
        fixture.open_playlists();
        let folded =
            fixture.update(|window, _| window.try_find("playlist-library-search-open").is_some());
        if folded {
            fixture.update(|window, cx| window.click("playlist-library-search-open", cx));
        }
        fixture.update(|window, _| {
            let field = window.find("playlist-library-search-input").bounds();
            let sort = window.find("playlist-sort").bounds();
            assert!(field.size.width > px(100.), "field too narrow at {width}");
            // Beside the sort when wide; on its own row under it when narrow.
            assert!(
                field.right() <= sort.left() || field.top() >= sort.bottom(),
                "field overlaps sort at {width}"
            );
            assert!(field.right() <= px(width - 32.), "field clipped at {width}");
            assert!(sort.right() <= px(width - 32.), "sort clipped at {width}");
            assert_eq!(
                window.find("playlist-library-search-input").focused(),
                Some(folded),
                "focus at {width}"
            );
        });
        fixture.no_commands();
    }
}
