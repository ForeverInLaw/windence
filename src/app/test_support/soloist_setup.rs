use super::*;
use spotify_gpui_client::{backend::StopReason, storage::PlayerChoice};

impl Fixture {
    fn soloist_event(&mut self, event: BackendEvent) {
        self.update(|_, cx| {
            let soloist = services::AppServices::soloist(cx);
            let rest = soloist.update(cx, |soloist, cx| soloist.handle_backend_event(event, cx));
            assert!(rest.is_none());
        });
    }

    fn chosen_player(&mut self) -> PlayerChoice {
        match self.backend.commands.try_recv().expect("player command") {
            BackendCommand::UsePlayer(player) => player,
            other => panic!("expected a player, got {other:?}"),
        }
    }

    fn shows(&mut self, id: &'static str) -> bool {
        self.update(|window, _| window.try_find(id).is_some())
    }
}

fn installed(days: i64) -> BackendEvent {
    BackendEvent::SoloistInstalled {
        expires: Some(chrono::Utc::now() + chrono::TimeDelta::days(days)),
    }
}

#[test]
fn a_pasted_key_sets_soloist_up_and_leaves_the_field() {
    let mut fixture = Fixture::new(true);
    assert!(!fixture.shows("soloist-set-up"));
    fixture.update(|window, cx| window.click("settings-player-soloist", cx));
    assert_eq!(fixture.chosen_player(), PlayerChoice::Soloist);
    fixture.update(|window, cx| window.click("soloist-set-up", cx));
    assert!(fixture.shows("soloist-error"));
    fixture.no_commands();

    fixture.update(|window, cx| {
        window.click("soloist-key", cx);
        window.input(" key-123 ", cx);
    });
    fixture.press("enter");
    match fixture.backend.commands.try_recv().expect("setup command") {
        BackendCommand::SetUpSoloist { key } => assert_eq!(key.as_deref(), Some("key-123")),
        other => panic!("expected a setup, got {other:?}"),
    }
    assert!(!fixture.shows("soloist-set-up"), "one setup at a time");

    fixture.soloist_event(installed(80));
    fixture.update(|window, cx| window.click("soloist-remove", cx));
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::RemoveSoloist)
    ));

    // Back at the form, the old key is gone.
    fixture.soloist_event(BackendEvent::SoloistInstalled { expires: None });
    fixture.update(|window, cx| window.click("soloist-set-up", cx));
    assert!(fixture.shows("soloist-error"));
    fixture.no_commands();
}

#[test]
fn a_failed_update_says_why_and_can_be_tried_again() {
    let mut fixture = Fixture::new(true);
    fixture.soloist_event(installed(80));
    fixture.update(|window, cx| window.click("soloist-update", cx));
    assert!(matches!(
        fixture.backend.commands.try_recv(),
        Ok(BackendCommand::SetUpSoloist { key: None })
    ));
    assert!(!fixture.shows("soloist-update"));

    fixture.soloist_event(installed(80));
    fixture.soloist_event(BackendEvent::SoloistSetupFailed("no network".into()));
    assert!(fixture.shows("soloist-error"));
    assert!(fixture.shows("soloist-update"));
}

#[test]
fn only_a_build_near_its_end_is_warned_about() {
    let mut fixture = Fixture::new(false);
    fixture.soloist_event(installed(30));
    assert!(!fixture.shows("action-notice"));
    fixture.soloist_event(installed(5));
    assert!(fixture.shows("action-notice"));
}

#[test]
fn a_refused_key_leads_to_the_soloist_settings() {
    let mut fixture = Fixture::new(false);
    let workspace = fixture.workspace.clone().expect("workspace fixture");
    let stop = |fixture: &mut Fixture, reason| {
        fixture.update(|_, cx| {
            let event = BackendEvent::PlaybackStopped {
                spotify_uri: "spotify:track:one".into(),
                reason,
            };
            workspace
                .update(cx, |workspace, cx| {
                    workspace.handle_backend_events(vec![event], cx)
                })
                .expect("live workspace");
        });
    };
    stop(&mut fixture, StopReason::Other("offline".into()));
    assert!(!fixture.shows("set-up-soloist"));

    stop(&mut fixture, StopReason::KeyRefused);
    fixture.update(|window, cx| window.click("set-up-soloist", cx));
    assert_eq!(fixture.chosen_player(), PlayerChoice::Soloist);
    assert!(fixture.route() == Route::Settings);
    assert!(fixture.shows("soloist-set-up"));
    assert!(!fixture.shows("action-notice"));
}

#[test]
fn someone_already_signed_in_is_offered_soloist_once() {
    let mut fixture = Fixture::new(false);
    let absent = || BackendEvent::SoloistInstalled { expires: None };
    fixture.soloist_event(absent());
    assert_eq!(fixture.chosen_player(), PlayerChoice::BuiltIn);
    assert!(fixture.shows("set-up-soloist"));

    fixture.update(|window, cx| window.click("dismiss-action-notice", cx));
    fixture.soloist_event(absent());
    assert!(!fixture.shows("action-notice"));
    fixture.no_commands();
}
