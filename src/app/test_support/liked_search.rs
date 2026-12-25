use super::*;

// The fixture opens on Liked Songs holding tracks 0, 1, 1 and 2, titled
// "Song 1", "Song 2", "Song 2" and "Song 3".

impl Fixture {
    fn search_liked(&mut self, query: &str) {
        self.press(SECONDARY_F);
        self.update(|window, cx| {
            assert_eq!(window.find("liked-search-input").focused(), Some(true));
            window.input(query, cx);
        });
    }

    fn liked_rows(&mut self) -> Vec<usize> {
        self.update(|window, _| {
            (0..4usize)
                .filter(|index| window.try_find(("spotify-track", *index)).is_some())
                .collect()
        })
    }
}

#[test]
fn liked_search_narrows_the_rows_and_survives_navigation_until_cleared() {
    let mut fixture = Fixture::new(false);
    fixture.search_liked("song 3");
    assert_eq!(fixture.liked_rows(), [3]);

    let workspace = fixture.workspace.clone().expect("workspace fixture");
    for route in [Route::Recent, Route::LikedSongs] {
        fixture.update(|_, cx| {
            workspace
                .upgrade()
                .expect("live workspace")
                .update(cx, |workspace, cx| workspace.navigate(route, cx));
        });
    }
    assert_eq!(fixture.liked_rows(), [3]);

    fixture.press(SECONDARY_F);
    fixture.press("escape");
    assert_eq!(fixture.liked_rows(), [0, 1, 2, 3]);
}

#[test]
fn playing_a_found_liked_song_queues_the_whole_collection() {
    let mut fixture = Fixture::new(false);
    fixture.search_liked("song 3");
    fixture.tab_to(("spotify-track", 3usize));
    fixture.press("enter");
    match fixture.backend.commands.try_recv().expect("play command") {
        BackendCommand::PlayContext { tracks, index, .. } => {
            assert_eq!(tracks, [track(0), track(1), track(1), track(2)]);
            assert_eq!(index, 3);
        }
        other => panic!("expected the full context, got {other:?}"),
    }
    fixture.no_commands();
}

#[test]
fn changing_accounts_clears_the_liked_search_and_hides_it_while_empty() {
    let mut fixture = Fixture::new(false);
    fixture.search_liked("song 3");
    let workspace = fixture.workspace.clone().expect("workspace fixture");
    fixture.update(|window, cx| {
        workspace
            .upgrade()
            .expect("live workspace")
            .update(cx, |workspace, cx| workspace.clear_account_data(window, cx));
    });
    fixture.press(SECONDARY_F);
    fixture.update(|window, _| assert!(window.try_find("liked-search-input").is_none()));

    fixture.update(|_, cx| crate::app::test_support::ready(cx));
    fixture.update(|window, _| {
        assert_eq!(window.find("liked-search-input").value(), Some(""));
    });
    assert_eq!(fixture.liked_rows(), [0, 1, 2, 3]);
}

#[test]
fn liked_search_fits_every_tier_and_folds_when_narrow_and_idle() {
    for (width, collapsed) in MATRIX {
        let cx = HeadlessAppContext::with_asset_source(
            Arc::new(NoopTextSystem),
            Arc::new(assets::AppAssets),
        );
        let mut fixture = Fixture::with_layout(cx, false, ThemePreference::Dark, width, collapsed);
        let folded = fixture.update(|window, _| window.try_find("liked-search-open").is_some());
        if folded {
            fixture.update(|window, cx| window.click("liked-search-open", cx));
        }
        fixture.update(|window, _| {
            let input = window.find("liked-search-input");
            let field = input.bounds();
            assert!(field.size.width > px(100.), "field too narrow at {width}");
            assert!(field.right() <= px(width - 32.), "field clipped at {width}");
            assert!(
                field.bottom() <= window.find("track-list").bounds().top(),
                "field overlaps the list at {width}"
            );
            assert_eq!(input.focused(), Some(folded), "focus at {width}");
        });
    }
}
