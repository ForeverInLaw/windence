use super::*;
use spotify_gpui_client::backend::StopReason;

impl Fixture {
    fn soloist_event(&mut self, event: BackendEvent) {
        self.update(|_, cx| {
            let soloist = services::AppServices::soloist(cx);
            let rest = soloist.update(cx, |soloist, cx| soloist.handle_backend_event(event, cx));
            assert!(rest.is_none());
        });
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
    let mut fixture = Fixture::new(true);
    let mut warning = |days| {
        fixture.soloist_event(installed(days));
        fixture.update(|_, cx| {
            services::AppServices::soloist(cx)
                .read(cx)
                .expiry_warning()
                .is_some()
        })
    };
    assert!(!warning(30));
    assert!(warning(5));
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
    assert!(fixture.route() == Route::Settings);
    assert!(!fixture.shows("action-notice"));
}
