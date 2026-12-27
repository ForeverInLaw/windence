use super::*;

use super::icons::CadenceIcon;

pub(super) const SPOTIFY_DASHBOARD_URL: &str = "https://developer.spotify.com/dashboard";
pub(super) const SPOTIFY_REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";

/// The context rail's fixed width.
pub(super) const ONBOARDING_RAIL_WIDTH: f32 = 420.;
/// The form column's widest layout.
pub(super) const ONBOARDING_FORM_MAX_WIDTH: f32 = 720.;
/// Space the sign-in window keeps between the rail and the form column
/// beyond their widths, so the two never touch and the form keeps air on
/// both sides at the fixed window size.
pub(super) const ONBOARDING_FORM_HEADROOM: f32 = 60.;

/// Height of the window drag strip along the onboarding top edge. Sits inside
/// the rail's 56px padding and the forms' 48px padding, so it covers nothing
/// interactive.
const ONBOARDING_TOP_STRIP_HEIGHT: f32 = 44.;

/// The frameless onboarding window drags from its top edge, carved around the
/// traffic lights like the main window's sidebar strip (see sidebar.rs).
fn onboarding_drag_strips() -> [Div; 2] {
    [
        window_drag_strip(0., TRAFFIC_LIGHT_BAND_RIGHT, ONBOARDING_TOP_STRIP_HEIGHT),
        window_drag_strip(
            TRAFFIC_LIGHT_BAND_BOTTOM,
            0.,
            ONBOARDING_TOP_STRIP_HEIGHT - TRAFFIC_LIGHT_BAND_BOTTOM,
        ),
    ]
}

/// What the setup screens ask the workspace to do.
pub(super) enum OnboardingEvent {
    Authenticate,
    DismissOverlay,
    Notice((String, NoticeSeverity)),
    ChangeSpotifyApp,
    RetryBackend,
    ClearError,
    /// The player is set up or the built-in one was chosen.
    PlayerReady,
}

/// The screens shown before Cadence has a usable Spotify session: setup,
/// sign-in, and the backend failure notice.
pub(super) struct Onboarding {
    session: Entity<session::Session>,
    client_id_input: Entity<InputState>,
    soloist: Entity<soloist::SoloistCard>,
    _soloist_subscription: Subscription,
    _client_id_subscription: Subscription,
    _focus_lost_subscription: Subscription,
    focus_handle: FocusHandle,
    /// The last error the surrounding window reported, shown alongside the form.
    last_error: Option<String>,
}

impl EventEmitter<OnboardingEvent> for Onboarding {}

impl Onboarding {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let client_id_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("32-character Client ID"));
        let subscription = cx.subscribe_in(
            &client_id_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.session
                        .update(cx, |session, cx| session.clear_setup_error(cx));
                }
                InputEvent::PressEnter { .. } => this.configure(window, cx),
                _ => {}
            },
        );
        let focus_handle = cx.focus_handle();
        let focus_lost_subscription = cx.on_focus_lost(window, |this, window, cx| {
            let target = window
                .focus_lost_restore_target(cx)
                .unwrap_or_else(|| this.focus_handle.clone());
            window.focus(&target, cx);
        });
        window.focus(&focus_handle, cx);
        let soloist_subscription =
            cx.observe(&services::AppServices::soloist(cx), |this, soloist, cx| {
                if this.session.read(cx).is_ready() && soloist.read(cx).signed_in() {
                    cx.emit(OnboardingEvent::PlayerReady);
                }
                cx.notify();
            });
        Self {
            session: services::AppServices::session(cx),
            soloist: cx.new(|cx| soloist::SoloistCard::new(window, cx)),
            _soloist_subscription: soloist_subscription,
            client_id_input,
            _client_id_subscription: subscription,
            _focus_lost_subscription: focus_lost_subscription,
            focus_handle,
            last_error: None,
        }
    }

    pub(super) fn show_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        if self.last_error != error {
            self.last_error = error;
            cx.notify();
        }
    }

    /// Focuses the Client ID field when the session asks for setup.
    pub(super) fn focus_setup_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.session.read(cx).state(),
            ConnectionState::SetupRequired
        ) && self
            .session
            .update(cx, |session, _| session.take_setup_focus())
        {
            window.focus(&self.client_id_input.read(cx).focus_handle(cx), cx);
        }
    }

    fn configure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let client_id = self.client_id_input.read(cx).value().trim().to_owned();
        if !valid_client_id(&client_id) {
            self.session.update(cx, |session, cx| {
                session.reject_client_id(
                    "Enter the 32-character Client ID from your Spotify app.",
                    cx,
                )
            });
            window.focus(&self.client_id_input.read(cx).focus_handle(cx), cx);
            cx.notify();
            return;
        }
        self.session
            .update(cx, |session, cx| session.configure(client_id, cx));
        cx.notify();
    }

    fn page(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = appearance::Appearance::palette(cx);
        let context_rail = self.onboarding_context_rail(cx);
        let content = match self.session.read(cx).state() {
            ConnectionState::Failed => self.backend_failure(cx),
            ConnectionState::SetupRequired => self.spotify_setup_form(window, cx),
            ConnectionState::AuthorizationRequired | ConnectionState::Connecting => {
                self.spotify_login_form(cx)
            }
            ConnectionState::Ready => self.player_form(cx),
            ConnectionState::Starting => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(Spinner::new().large()),
        };

        div()
            .id("spotify-onboarding")
            .key_context("Cadence")
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|_, _: &DismissOverlay, _, cx| {
                    cx.emit(OnboardingEvent::DismissOverlay)
                }),
            )
            .size_full()
            .relative()
            .bg(rgb(palette.surface))
            .font_family("Inter")
            .text_color(rgb(palette.text))
            .child(
                div()
                    .id("onboarding-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .h_full()
                            .min_h(px(640.))
                            .w_full()
                            .flex()
                            .child(context_rail)
                            .child(content),
                    ),
            )
            // The lights float over the window, so they live outside the
            // scroll container above.
            .when(cfg!(target_os = "windows"), |page| {
                page.children(onboarding_drag_strips())
                    .child(super::chrome::windows_traffic_lights())
            })
    }

    fn backend_failure(&self, cx: &mut Context<Self>) -> Div {
        let palette = appearance::Appearance::palette(cx);
        div().flex_1().flex().items_center().justify_center().child(
            div()
                .w(px(420.))
                .p(px(32.))
                .rounded(px(16.))
                .border_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.canvas))
                .child(
                    div()
                        .text_size(px(24.))
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .text_color(rgb(palette.text_primary))
                        .child("Windence could not start"),
                )
                .child(
                    div()
                        .mt(px(12.))
                        .text_size(px(14.))
                        .line_height(relative(1.5))
                        .text_color(rgb(palette.text_muted))
                        .child(
                            self.last_error
                                .clone()
                                .unwrap_or_else(|| "The backend stopped unexpectedly.".to_owned()),
                        ),
                )
                .child(div().mt(px(24.)).flex().child(
                    components::pill(palette, "retry-backend", "Try again", true).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(OnboardingEvent::RetryBackend)),
                    ),
                )),
        )
    }

    fn onboarding_context_rail(&self, cx: &mut Context<Self>) -> Div {
        let palette = appearance::Appearance::palette(cx);
        let show_configuration = matches!(
            self.session.read(cx).state(),
            ConnectionState::AuthorizationRequired | ConnectionState::Connecting
        );
        div()
            .w(px(ONBOARDING_RAIL_WIDTH))
            .flex_none()
            .p(px(56.))
            .border_r_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.canvas))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(img(services::AppServices::brand_mark(cx)).size(px(40.)).flex_none())
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.text_primary))
                            .child("Windence"),
                    ),
            )
            .child(
                div()
                    .mt(px(56.))
                    .text_size(px(30.))
                    .line_height(relative(1.12))
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .text_color(rgb(palette.text_primary))
                    .child("Your Spotify,\nin Windence"),
            )
            .child(
                div()
                    .mt(px(20.))
                    .text_size(px(14.))
                    .line_height(relative(1.55))
                    .text_color(rgb(palette.text_muted))
                    .child(
                        "Use a Spotify developer app you control. Windence stores only its public Client ID.",
                    ),
            )
            .when(show_configuration, |rail| {
                rail.child(self.spotify_login_configuration(cx)).child(
                    div()
                        .mt(px(12.))
                        .text_size(px(12.))
                        .text_color(rgb(palette.text_muted))
                        .child(token_storage_note()),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .justify_start()
                    .child(components::privacy_policy_button(palette)),
            )
    }

    fn spotify_login_configuration(&self, cx: &mut Context<Self>) -> Div {
        let palette = appearance::Appearance::palette(cx);
        let connecting = matches!(self.session.read(cx).state(), ConnectionState::Connecting);
        let client_id = self
            .session
            .read(cx)
            .client_id()
            .cloned()
            .unwrap_or_default();
        let dashboard_url = format!("{SPOTIFY_DASHBOARD_URL}/{client_id}");

        div()
            .mt(px(32.))
            .p(px(16.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.surface))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.text_muted))
                    .child(
                        if self.session.read(cx).client_id_source()
                            == Some(ClientIdSource::Environment)
                        {
                            "From environment"
                        } else {
                            "Saved in Windence"
                        },
                    ),
            )
            .child(
                div()
                    .mt(px(6.))
                    .text_size(px(13.))
                    .text_color(rgb(palette.text_primary))
                    .child(client_id),
            )
            .when(
                !connecting
                    && self.session.read(cx).client_id_source() == Some(ClientIdSource::Saved),
                |card| {
                    card.child(
                        div().mt(px(14.)).flex().justify_start().child(
                            components::settings_button(
                                palette,
                                "login-change-spotify-app",
                                "Change developer app",
                            )
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(OnboardingEvent::ChangeSpotifyApp);
                            })),
                        ),
                    )
                },
            )
            .when(
                self.session.read(cx).client_id_source() == Some(ClientIdSource::Environment),
                |card| {
                    card.child(
                        components::settings_button(
                            palette,
                            "login-open-spotify-dashboard",
                            "Open dashboard",
                        )
                        .mt(px(14.))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.open_url(&dashboard_url);
                        })),
                    )
                    .child(
                        div()
                            .mt(px(10.))
                            .text_size(px(12.))
                            .line_height(relative(1.4))
                            .text_color(rgb(palette.text_muted))
                            .child("Change SPOTIFY_CLIENT_ID outside Windence."),
                    )
                },
            )
    }

    fn onboarding_task_header(
        palette: CadencePalette,
        title: &'static str,
        detail: &'static str,
    ) -> Div {
        div()
            .child(
                div()
                    .text_size(px(28.))
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(title),
            )
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(14.))
                    .text_color(rgb(palette.text_muted))
                    .child(detail),
            )
    }

    fn spotify_setup_form(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let palette = appearance::Appearance::palette(cx);
        let error = self.session.read(cx).setup_error().cloned();
        let has_error = error.is_some();
        div()
            .flex_1()
            .w_full()
            .max_w(px(ONBOARDING_FORM_MAX_WIDTH))
            .mx_auto()
            .min_w_0()
            .p(px(48.))
            .flex()
            .flex_col()
            .child(Self::onboarding_task_header(palette, "Set up Spotify", "Two steps, about two minutes."))
            .child(
                div()
                    .mt(px(28.))
                    .flex()
                    .gap(px(16.))
                    .child(Self::onboarding_step_number(palette, "1"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Self::onboarding_step_title(palette, "Create a Spotify app"))
                            .child(Self::onboarding_detail(palette,
                                "Select Web API in the Spotify developer dashboard.",
                            ))
                            .child(
                                components::settings_button(palette,
                                    "open-spotify-dashboard",
                                    "Open Spotify dashboard",
                                )
                                    .mt(px(16.))
                                    .w(px(220.))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.open_url(SPOTIFY_DASHBOARD_URL);
                                    })),
                            )
                            .child(
                                div()
                                    .mt(px(24.))
                                    .text_size(px(14.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.text_primary))
                                    .child("Add this redirect URI"),
                            )
                            .child(
                                div()
                                    .mt(px(8.))
                                    .h(px(48.))
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                             .flex_1()
                                             .min_w_0()
                                             .px(px(14.))
                                            .text_size(px(14.))
                                            .text_color(rgb(palette.text_primary))
                                            .child(SPOTIFY_REDIRECT_URI),
                                    )
                                    .child(
                                        components::icon_button_with(appearance::Appearance::palette(cx),
                                            "copy-spotify-redirect",
                                            CadenceIcon::Copy,
                                            16.,
                                            "Copy redirect URI",
                                        )
                                            .size(px(36.))
                                            .mr(px(6.))
                                            .rounded(px(8.))
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    SPOTIFY_REDIRECT_URI.to_owned(),
                                                ));
                                                cx.emit(OnboardingEvent::Notice((
                                                    "Redirect URI copied".to_owned(),
                                                    NoticeSeverity::Confirmation,
                                                )));
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .mt(px(28.))
                    .flex()
                    .gap(px(16.))
                    .child(Self::onboarding_step_number(palette, "2"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Self::onboarding_step_title(palette, "Add your Client ID"))
                            .child(Self::onboarding_detail(palette,
                                "Copy it from Basic Information in your Spotify app.",
                            ))
                            .child(
                                div()
                                    .mt(px(16.))
                                    .text_size(px(14.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.text_primary))
                                    .child("Spotify Client ID"),
                            )
                            .child(
                                div().mt(px(8.)).child(self.spotify_client_id_field(palette, window, cx)),
                            )
                            .when_some(error, |form, error| {
                                form.child(
                                    div()
                                        .mt(px(8.))
                                        .pl(px(8.))
                                        .border_l_1()
                                        .border_color(rgb(palette.danger))
                                        .text_size(px(12.))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child(error),
                                )
                            })
                            .when(!has_error, |form| {
                                form.child(
                                    div()
                                        .mt(px(8.))
                                        .text_size(px(12.))
                                        .text_color(rgb(palette.text_muted))
                                        .child(
                                            "Client IDs are public. Never enter your client secret.",
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .mt(px(16.))
                                    .flex()
                                    .justify_start()
                                    .child(
                                        components::pill(appearance::Appearance::palette(cx),
                                            "save-spotify-client-id",
                                            "Log in with Spotify",
                                            true,
                                        )
                                        .h(px(48.))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.configure(window, cx);
                                        })),
                                    ),
                            ),
                    ),
            )
    }

    fn spotify_client_id_field(&self, palette: CadencePalette, window: &Window, cx: &App) -> Div {
        components::text_field_frame(palette, &self.client_id_input, window, cx)
            .h(px(48.))
            .w_full()
            .child(
                Input::new(&self.client_id_input)
                    .id("client-id-input")
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .px_0()
                    .h_full()
                    .flex_1()
                    .min_w_0(),
            )
    }

    fn player_form(&self, cx: &mut Context<Self>) -> Div {
        let palette = appearance::Appearance::palette(cx);
        let installed = services::AppServices::soloist(cx).read(cx).installed();
        div()
            .flex_1()
            .w_full()
            .max_w(px(ONBOARDING_FORM_MAX_WIDTH))
            .mx_auto()
            .min_w_0()
            .p(px(48.))
            .flex()
            .flex_col()
            .justify_center()
            .child(Self::onboarding_task_header(
                palette,
                "Set up Soloist",
                "Windence plays your music through Soloist, a player made by Spotify.",
            ))
            .child(div().mt(px(32.)).child(self.soloist.clone()))
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .justify_start()
                    .child(if installed {
                        components::settings_button(palette, "onboarding-continue", "Continue")
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(OnboardingEvent::PlayerReady)),
                            )
                    } else {
                        components::settings_button(
                            palette,
                            "onboarding-built-in-player",
                            "Use the built-in player",
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            let saved = services::AppServices::soloist(cx)
                                .update(cx, |soloist, cx| {
                                    soloist.choose(PlayerChoice::BuiltIn, cx)
                                });
                            if saved {
                                cx.emit(OnboardingEvent::PlayerReady);
                            }
                        }))
                    }),
            )
    }

    fn spotify_login_form(&mut self, cx: &mut Context<Self>) -> Div {
        let palette = appearance::Appearance::palette(cx);
        let connecting = matches!(self.session.read(cx).state(), ConnectionState::Connecting);
        let configuration_blocked = self.session.read(cx).configuration_blocked();
        div()
            .flex_1()
            .w_full()
            .max_w(px(ONBOARDING_FORM_MAX_WIDTH))
            .mx_auto()
            .min_w_0()
            .p(px(48.))
            .flex()
            .flex_col()
            .justify_center()
            .child(Self::onboarding_task_header(palette,
                "Log in to Spotify",
                "Spotify will ask you to approve Windence twice: first for your library, then for playback.",
            ))
            .when(!configuration_blocked, |form| {
                form.child(div().mt(px(32.)).flex().justify_start().child(if connecting {
                    components::pill(appearance::Appearance::palette(cx), "spotify-login-pending", "Log in with Spotify", true)
                        .disabled(true)
                        .h(px(48.))
                        .gap(px(8.))
                        .cursor_default()
                        .child(Spinner::new().small())
                } else {
                    components::pill(appearance::Appearance::palette(cx), "spotify-login", "Log in with Spotify", true)
                        .h(px(48.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.emit(OnboardingEvent::ClearError);
                            this.session
                                .update(cx, |session, cx| session.set_connecting(cx));
                            cx.emit(OnboardingEvent::Authenticate);
                            cx.notify();
                        }))
                }))
            })
            .when_some(self.last_error.clone(), |form, error| {
                form.child(
                    div()
                        .mt(px(16.))
                        .pl(px(8.))
                        .border_l_1()
                        .border_color(rgb(palette.danger))
                        .text_size(px(13.))
                        .text_color(rgb(palette.text_primary))
                        .child(error),
                )
            })
    }

    fn onboarding_step_number(palette: CadencePalette, number: &'static str) -> Div {
        div()
            .size(px(32.))
            .flex_none()
            .rounded(px(16.))
            .border_1()
            .border_color(rgb(palette.border))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(rgb(palette.text_primary))
            .child(number)
    }

    fn onboarding_step_title(palette: CadencePalette, title: &'static str) -> Div {
        div()
            .text_size(px(19.))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(rgb(palette.text_primary))
            .child(title)
    }

    fn onboarding_detail(palette: CadencePalette, detail: &'static str) -> Div {
        div()
            .mt(px(8.))
            .text_size(px(14.))
            .text_color(rgb(palette.text_muted))
            .child(detail)
    }
}

impl Render for Onboarding {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page(window, cx)
    }
}

/// Where the OAuth tokens actually live, selected per target OS to match
/// the keyring default backend each platform compiles in.
fn token_storage_note() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "No client secret needed. Tokens stay in Keychain."
    }
    #[cfg(target_os = "windows")]
    {
        "No client secret needed. Tokens stay in Windows Credential Manager."
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "No client secret needed. Tokens stay in the system credential store."
    }
}
