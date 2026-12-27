use super::{initialize, settle, track, workspace};
use crate::app::{appearance::Appearance, assets, page::PageEvent, services::AppServices, windows};
use gpui_kit::component::Theme;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{HeadlessAppContext, NoopTextSystem};
use spotify_gpui_client::{
    backend::{BackendCommand, BackendEvent},
    engine::SoloistSignIn,
    model,
    storage::{PlayerChoice, ThemePreference},
};
use std::sync::Arc;

fn context() -> HeadlessAppContext {
    HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(assets::AppAssets))
}

#[test]
fn opening_and_reopening_windows_keeps_the_bundled_font_across_theme_changes() {
    let mut cx = context();
    cx.update(|cx| {
        initialize(cx, ThemePreference::Dark);
        super::ready(cx);
        windows::open_main_window(cx);
    });

    for preference in [ThemePreference::Light, ThemePreference::Dark] {
        cx.update(|cx| {
            let handle = AppServices::main_window(cx).expect("main window");
            handle
                .update(cx, |_, window, cx| {
                    Appearance::set_preference(preference, window, cx);
                    assert_eq!(Theme::global(cx).font_family.as_ref(), "Inter");
                    window.remove_window();
                })
                .unwrap();
        });
        cx.run_until_parked();
        cx.update(windows::show_app_window);
    }
    cx.update(|cx| {
        assert!(AppServices::main_window(cx).is_some());
        assert_eq!(Theme::global(cx).font_family.as_ref(), "Inter");
    });
}

#[test]
fn closing_a_workspace_releases_its_views_and_pending_home_request() {
    let mut cx = context();
    let mut backend = cx.update(|cx| initialize(cx, ThemePreference::Dark));
    let (window, workspace) = workspace(&mut cx, 1280., 820.);
    let weak_workspace = workspace.downgrade();
    let weak_home = cx.update(|cx| {
        let home = workspace.read(cx).home.clone();
        home.update(cx, |home, cx| home.revalidate(cx));
        home.downgrade()
    });
    let BackendCommand::LoadHomeFeed { respond } = backend.commands.try_recv().unwrap() else {
        panic!("expected a Home request");
    };
    drop(workspace);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    assert!(weak_workspace.upgrade().is_none());
    assert!(weak_home.upgrade().is_none());
    assert!(
        respond
            .send(Ok(model::HomeFeed {
                greeting: None,
                shelves: vec![]
            }))
            .is_err()
    );
}

#[test]
fn reopening_a_workspace_keeps_process_playback_and_routes_home_events_once() {
    let mut cx = context();
    let mut backend = cx.update(|cx| initialize(cx, ThemePreference::Dark));
    let (window, old_workspace) = workspace(&mut cx, 1280., 820.);
    let old_home = cx.update(|cx| old_workspace.read(cx).home.clone());
    let player = cx.update(|cx| AppServices::player(cx));
    let library = cx.update(|cx| AppServices::library(cx));
    drop(old_workspace);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // A page retained by a caller cannot act through a closed workspace.
    cx.update(|cx| {
        old_home.update(cx, |_, cx| cx.emit(PageEvent::StartRadio(track(0))));
        AppServices::player(cx).update(cx, |player, cx| player.toggle(cx));
    });
    assert!(matches!(
        backend.commands.try_recv(),
        Ok(BackendCommand::Resume)
    ));
    assert!(backend.commands.try_recv().is_err());

    let (window, new_workspace) = workspace(&mut cx, 1280., 820.);
    cx.update(|cx| {
        assert_eq!(AppServices::player(cx), player);
        assert_eq!(AppServices::library(cx), library);
        new_workspace.read(cx).home.clone().update(cx, |_, cx| {
            cx.emit(PageEvent::OpenArtist(model::ArtistRef {
                name: "Artist".into(),
                source_id: Some("artist-1".into()),
                spotify_uri: Some("spotify:artist:artist-1".into()),
            }));
        });
    });
    settle(&mut cx, window.into());
    let BackendCommand::LoadArtist { source_id, .. } = backend.commands.try_recv().unwrap() else {
        panic!("expected the Home card's artist request");
    };
    assert_eq!(source_id, "artist-1");
    assert!(backend.commands.try_recv().is_err());
}

/// Signs in through the sign-in window, up to the choice of a player.
fn signed_in(cx: &mut HeadlessAppContext) -> gpui_kit::AnyWindowHandle {
    let sign_in = cx.update(|cx| {
        windows::ensure_onboarding_window(cx);
        super::ready(cx);
        windows::sync_windows(cx);
        assert!(AppServices::main_window(cx).is_none());
        AppServices::onboarding_window(cx).expect("the sign-in window asks for a player")
    });
    settle(cx, sign_in);
    sign_in
}

#[test]
fn signing_in_goes_on_to_the_player_and_then_to_the_main_window() {
    let mut cx = context();
    let mut backend = cx.update(|cx| initialize(cx, ThemePreference::Dark));
    let sign_in = signed_in(&mut cx);
    cx.update_window(sign_in, |_, window, cx| {
        window.click("onboarding-built-in-player", cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(matches!(
        backend.commands.try_recv(),
        Ok(BackendCommand::UsePlayer(PlayerChoice::BuiltIn))
    ));
    cx.update(|cx| {
        assert!(AppServices::onboarding_window(cx).is_none());
        assert!(AppServices::main_window(cx).is_some());
    });
}

#[test]
fn the_main_window_opens_once_soloist_is_signed_in() {
    let mut cx = context();
    let _backend = cx.update(|cx| initialize(cx, ThemePreference::Dark));
    signed_in(&mut cx);
    let mut soloist = |event| {
        cx.update(|cx| {
            let soloist = AppServices::soloist(cx);
            soloist.update(cx, |soloist, cx| soloist.handle_backend_event(event, cx));
        });
        cx.run_until_parked();
        cx.update(|cx| AppServices::main_window(cx).is_some())
    };
    let expires = Some(chrono::Utc::now() + chrono::TimeDelta::days(80));
    assert!(!soloist(BackendEvent::SoloistInstalled { expires }));
    assert!(!soloist(BackendEvent::SoloistSignIn(
        SoloistSignIn::NeedsSpotifyApp
    )));
    assert!(soloist(BackendEvent::SoloistSignIn(SoloistSignIn::Done)));
}
