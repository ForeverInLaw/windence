use super::*;

use chrono::{DateTime, Local, TimeDelta, Utc};
use gpui_kit::TestSupportExt as _;
use spotify_gpui_client::engine::{SoloistSignIn, valid_soloist_key};

use super::icons::CadenceIcon;

/// How long before a build stops working the listener is told.
const EXPIRY_WARNING: TimeDelta = TimeDelta::days(14);

const BUSY: &str = "Windence is busy. Try again in a moment";

/// Soloist as the backend last described it. Owned by the services global, so
/// closing the window does not lose track of a download.
pub(super) struct Soloist {
    backend: BackendHandle,
    /// When the build stops working. `None` while Soloist is not set up.
    expires: Option<DateTime<Utc>>,
    sign_in: SoloistSignIn,
    /// What is being done to it now, in words.
    working: Option<&'static str>,
    error: Option<String>,
}

/// The backend has said whether Soloist is there and until when it works.
pub(super) struct SoloistChecked;

impl EventEmitter<SoloistChecked> for Soloist {}

impl Soloist {
    pub(super) fn new(backend: BackendHandle) -> Self {
        Self {
            backend,
            expires: None,
            sign_in: SoloistSignIn::default(),
            working: None,
            error: None,
        }
    }

    /// Takes in what is about Soloist and hands back everything else.
    pub(super) fn handle_backend_event(
        &mut self,
        event: BackendEvent,
        cx: &mut Context<Self>,
    ) -> Option<BackendEvent> {
        match event {
            BackendEvent::SoloistInstalled { expires } => {
                self.expires = expires;
                if expires.is_none() {
                    self.sign_in = SoloistSignIn::default();
                }
                self.working = None;
                self.error = None;
                cx.emit(SoloistChecked);
            }
            BackendEvent::SoloistSignIn(sign_in) => self.sign_in = sign_in,
            BackendEvent::SoloistSetupFailed(error) => {
                self.working = None;
                self.error = Some(error);
            }
            event => return Some(event),
        }
        cx.notify();
        None
    }

    /// What to tell the listener when the build is about to stop working.
    pub(super) fn expiry_warning(&self) -> Option<String> {
        let expires = self.expires?;
        (expires - Utc::now() < EXPIRY_WARNING).then(|| {
            let day = day(expires);
            format!("This version of Soloist works until {day}. Update it in Settings")
        })
    }

    pub(super) fn installed(&self) -> bool {
        self.expires.is_some()
    }

    pub(super) fn signed_in(&self) -> bool {
        self.sign_in == SoloistSignIn::Done
    }

    /// What plays the music now, or will once it is set up.
    pub(super) fn player(&self, cx: &App) -> PlayerChoice {
        let choice = services::AppServices::preferences(cx).player;
        choice.unwrap_or(if self.installed() {
            PlayerChoice::Soloist
        } else {
            PlayerChoice::BuiltIn
        })
    }

    pub(super) fn failed(&self) -> bool {
        self.error.is_some()
    }

    /// Changes the player, unless the backend is too busy to hear of it. Says
    /// whether it was changed.
    pub(super) fn choose(&mut self, player: PlayerChoice, cx: &mut Context<Self>) -> bool {
        let sent = self.backend.send(BackendCommand::UsePlayer(player));
        self.error = if sent {
            services::AppServices::set_player(player, cx)
                .err()
                .map(|error| format!("The player will change back at the next launch: {error}"))
        } else {
            Some(BUSY.to_owned())
        };
        cx.notify();
        sent
    }

    fn set_up(&mut self, key: &str, cx: &mut Context<Self>) {
        let key = key.trim();
        if valid_soloist_key(key) {
            let chosen = services::AppServices::preferences(cx).player;
            if chosen != Some(PlayerChoice::Soloist) && !self.choose(PlayerChoice::Soloist, cx) {
                return;
            }
            let key = Some(key.to_owned());
            self.request(
                BackendCommand::SetUpSoloist { key },
                "Downloading Soloist",
                cx,
            );
        } else {
            self.error = Some("Paste the API key from your Spotify dashboard".to_owned());
            cx.notify();
        }
    }

    fn update(&mut self, cx: &mut Context<Self>) {
        let command = BackendCommand::SetUpSoloist { key: None };
        self.request(command, "Updating Soloist", cx);
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        self.request(BackendCommand::RemoveSoloist, "Removing Soloist", cx);
    }

    fn request(&mut self, command: BackendCommand, working: &'static str, cx: &mut Context<Self>) {
        if self.backend.send(command) {
            self.working = Some(working);
            self.error = None;
        } else {
            self.error = Some(BUSY.to_owned());
        }
        cx.notify();
    }
}

fn day(date: DateTime<Utc>) -> String {
    date.with_timezone(&Local).format("%-d %B %Y").to_string()
}

/// Sets Soloist up, updates it and removes it, on the settings page.
pub(super) struct SoloistCard {
    soloist: Entity<Soloist>,
    key_input: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl SoloistCard {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let soloist = services::AppServices::soloist(cx);
        let key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Soloist API key")
                .masked(true)
        });
        let subscriptions = [
            cx.observe_in(&soloist, window, |this, soloist, window, cx| {
                // The key is saved by now, so it need not stay in the field.
                if soloist.read(cx).expires.is_some() && !this.key_input.read(cx).value().is_empty()
                {
                    this.key_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                cx.notify();
            }),
            cx.subscribe(&key_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.set_up(cx);
                }
            }),
        ];
        Self {
            soloist,
            key_input,
            _subscriptions: subscriptions,
        }
    }

    fn set_up(&mut self, cx: &mut Context<Self>) {
        let key = self.key_input.read(cx).value();
        self.soloist
            .update(cx, |soloist, cx| soloist.set_up(&key, cx));
    }

    fn key_form(&self, palette: CadencePalette, window: &Window, cx: &mut Context<Self>) -> Div {
        div()
            .child(
                components::button(palette, "soloist-open-dashboard")
                    .text_size(px(13.))
                    .text_color(rgb(palette.link))
                    .underline()
                    .gap(px(5.))
                    .justify_start()
                    .child("Create an API key in your Spotify dashboard")
                    .child(components::icon(
                        CadenceIcon::ExternalLink,
                        11.,
                        palette.link,
                    ))
                    .on_click(|_, _, cx| {
                        cx.open_url(&format!("{}/soloist", onboarding::SPOTIFY_DASHBOARD_URL));
                    }),
            )
            .child(
                div()
                    .mt(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        components::text_field_frame(palette, &self.key_input, window, cx)
                            .h(tokens::CONTROL_SIZE)
                            .flex_1()
                            .min_w_0()
                            .child(
                                Input::new(&self.key_input)
                                    .id("soloist-key")
                                    .aria_label("Soloist API key")
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .px_0()
                                    .h_full()
                                    .flex_1()
                                    .min_w_0(),
                            ),
                    )
                    .child(
                        components::settings_button(palette, "soloist-set-up", "Set up")
                            .flex_none()
                            .on_click(cx.listener(|this, _, _, cx| this.set_up(cx))),
                    ),
            )
    }

    fn installed(
        &self,
        palette: CadencePalette,
        expires: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let (title, detail) = match self.soloist.read(cx).sign_in {
            SoloistSignIn::NeedsSpotifyApp => (
                "Choose Windence in the Spotify app",
                "Windence could not sign Soloist in by itself. Open Spotify on your phone, on the same network, and pick Windence from the device list.".to_owned(),
            ),
            SoloistSignIn::InProgress => (
                "Signing in to Spotify…",
                "This takes a few seconds.".to_owned(),
            ),
            SoloistSignIn::NotRunning | SoloistSignIn::Done => (
                "Soloist is set up",
                format!("This version works until {}.", day(expires)),
            ),
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .child(components::setting_text(palette, title, detail))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .child(
                        components::settings_button(palette, "soloist-update", "Update").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.soloist.update(cx, |soloist, cx| soloist.update(cx));
                            }),
                        ),
                    )
                    .child(
                        components::settings_button(palette, "soloist-remove", "Remove").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.soloist.update(cx, |soloist, cx| soloist.remove(cx));
                            }),
                        ),
                    ),
            )
    }
}

impl Render for SoloistCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        let soloist = self.soloist.read(cx);
        let error = soloist.error.clone();
        let content = match (soloist.working, soloist.expires) {
            (Some(working), _) => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(14.))
                .text_color(rgb(palette.text_primary))
                .child(Spinner::new().small())
                .child(working),
            (None, Some(expires)) => self.installed(palette, expires, cx),
            (None, None) => self.key_form(palette, window, cx),
        };
        div()
            .rounded(px(16.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.canvas))
            .p(px(20.))
            .child(content)
            .when_some(error, |card, error| {
                card.child(
                    div()
                        .id("soloist-error")
                        .test_support()
                        .aria_label(error.clone())
                        .mt(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .text_color(rgb(palette.text_primary))
                        .child(
                            components::icon(CadenceIcon::CircleAlert, 16., palette.danger)
                                .flex_shrink_0(),
                        )
                        .child(div().min_w_0().child(error)),
                )
            })
    }
}
