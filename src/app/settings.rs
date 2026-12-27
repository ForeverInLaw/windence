use super::*;

use super::icons::CadenceIcon;
use gpui_kit::component::FocusableExt as _;

/// What the settings page asks the workspace to do.
pub(super) enum SettingsEvent {
    RequestAppChange,
    SetTheme(ThemePreference),
    SetAutoplay(bool),
    SetReportPlays(bool),
}

/// The settings page: appearance and the Spotify developer app.
pub(super) struct Settings {
    session: Entity<session::Session>,
    soloist: Entity<soloist::SoloistCard>,
}

impl EventEmitter<SettingsEvent> for Settings {}

impl Settings {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            session: services::AppServices::session(cx),
            soloist: cx.new(|cx| soloist::SoloistCard::new(window, cx)),
        }
    }

    fn page(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = appearance::Appearance::palette(cx);
        let session = self.session.read(cx);
        let saved_configuration = session.client_id_source() == Some(ClientIdSource::Saved);
        let environment_configuration =
            session.client_id_source() == Some(ClientIdSource::Environment);
        let client_id = session.client_id().cloned().unwrap_or_default();
        let dashboard_url = format!("{}/{client_id}", onboarding::SPOTIFY_DASHBOARD_URL);
        let preferences = services::AppServices::preferences(cx);
        let autoplay = preferences.autoplay;
        let report_plays = preferences.report_plays;
        let soloist = services::AppServices::soloist(cx).read(cx);
        let player = soloist.player(cx);
        let show_soloist =
            player == PlayerChoice::Soloist || soloist.installed() || soloist.failed();

        div()
            .id("settings-page")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(tokens::SETTINGS_MAX_WIDTH)
                    .mx_auto()
                    .px(px(40.))
                    .pt(px(28.))
                    .pb(px(64.))
                    .child(
                        div()
                            .child(Self::settings_section_header(palette,
                                "Appearance",
                                "Choose how Windence looks.",
                            ))
                            .child(
                                Self::options(palette)
                                    .child(self.appearance_option(
                                        "settings-appearance-system",
                                        CadenceIcon::SunMoon,
                                        "System",
                                        ThemePreference::System,
                                        cx,
                                    ))
                                    .child(self.appearance_option(
                                        "settings-appearance-light",
                                        CadenceIcon::Sun,
                                        "Light",
                                        ThemePreference::Light,
                                        cx,
                                    ))
                                    .child(self.appearance_option(
                                        "settings-appearance-dark",
                                        CadenceIcon::Moon,
                                        "Dark",
                                        ThemePreference::Dark,
                                        cx,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(48.))
                            .child(Self::settings_section_header(palette,
                                "Player",
                                "Soloist is made by Spotify. The built-in player needs no setup and gives the DJ a voice, but Spotify blocks it for some accounts.",
                            ))
                            .child(
                                Self::options(palette)
                                    .child(Self::player_option(
                                        "settings-player-soloist",
                                        CadenceIcon::Headphones,
                                        "Soloist",
                                        PlayerChoice::Soloist,
                                        player,
                                        cx,
                                    ))
                                    .child(Self::player_option(
                                        "settings-player-built-in",
                                        CadenceIcon::Music,
                                        "Built-in",
                                        PlayerChoice::BuiltIn,
                                        player,
                                        cx,
                                    )),
                            )
                            .when(show_soloist, |section| {
                                section.child(div().mt(px(12.)).child(self.soloist.clone()))
                            }),
                    )
                    .child(
                        div()
                            .mt(px(48.))
                            .child(Self::settings_section_header(palette,
                                "Playback",
                                "What happens when the queue ends, and where your plays are recorded.",
                            ))
                            .child(
                                div()
                                    .mt(px(16.))
                                    .rounded(px(16.))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .bg(rgb(palette.canvas))
                                    .p(px(20.))
                                    .child(Self::switch_row(
                                        palette,
                                        "settings-autoplay",
                                        "Autoplay",
                                        "Keep the music going with similar songs when the queue ends.",
                                        autoplay,
                                        SettingsEvent::SetAutoplay,
                                        window,
                                        cx,
                                    ))
                                    .child(div().mt(px(20.)).child(Self::switch_row(
                                        palette,
                                        "settings-report-plays",
                                        "Report plays to Spotify",
                                        "Add songs you play here to your Spotify history. Spotify does not support this for other apps, so turn it on at your own risk.",
                                        report_plays,
                                        SettingsEvent::SetReportPlays,
                                        window,
                                        cx,
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(48.))
                            .child(Self::settings_section_header(palette,
                                "Spotify",
                                "Manage the developer app Windence uses to connect to Spotify.",
                            ))
                            .child(
                                div()
                                    .mt(px(16.))
                                    .rounded(px(16.))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .bg(rgb(palette.canvas))
                                    .p(px(20.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(20.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_size(px(14.))
                                                            .font_weight(
                                                                gpui_kit::FontWeight::MEDIUM,
                                                            )
                                                            .text_color(rgb(palette.text_primary))
                                                            .child(if environment_configuration {
                                                                "Configured by SPOTIFY_CLIENT_ID"
                                                            } else {
                                                                "Spotify developer app"
                                                            }),
                                                    )
                                                    .child(
                                                        components::button(palette,
                                                            "settings-open-spotify-dashboard",
                                                        )
                                                            .mt(px(4.))
                                                            .text_size(px(13.))
                                                            .text_color(rgb(palette.link))
                                                            .underline()
                                                            .gap(px(5.))
                                                            .justify_start()
                                                            .child(client_id)
                                                            .child(components::icon(
                                                                CadenceIcon::ExternalLink,
                                                                11.,
                                                                palette.link,
                                                            ))
                                                            .on_click(cx.listener(
                                                                move |_, _, _, cx| {
                                                                    cx.open_url(&dashboard_url);
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_none()
                                                    .gap(px(8.))
                                                    .when(
                                                        saved_configuration,
                                                        |actions| {
                                                            actions.child(
                                                                components::settings_button(palette,
                                                                    "settings-change-spotify-app",
                                                                    "Change developer app",
                                                                )
                                                                .on_click(cx.listener(
                                                                    |_, _, _, cx| {
                                                                        cx.emit(
                                                                            SettingsEvent::RequestAppChange,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        },
                                                    ),
                                            ),
                                    )
                                    .when(environment_configuration, |card| {
                                        card.child(
                                            div()
                                                .mt(px(12.))
                                                .text_size(px(13.))
                                                .line_height(relative(1.45))
                                                .text_color(rgb(palette.text))
                                                .child(
                                                    "Quit Windence and update the environment variable to change the developer app.",
                                                ),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(24.))
                            .flex()
                            .justify_start()
                            .child(components::privacy_policy_button(palette)),
                    ),
            )
    }

    /// One setting that is either on or off: its name, what it does and its
    /// switch. Clicking the switch emits `event` with the new value.
    #[allow(clippy::too_many_arguments)]
    fn switch_row(
        palette: CadencePalette,
        id: &'static str,
        title: &'static str,
        detail: &'static str,
        checked: bool,
        event: fn(bool) -> SettingsEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .child(components::setting_text(palette, title, detail))
            .child(
                div().key_context(components::CONTROL_KEY_CONTEXT).child(
                    Switch::new(id)
                        .accessibility_label(title)
                        .checked(checked)
                        .focus_ring(window.last_input_was_keyboard())
                        .on_click(cx.listener(move |_, checked: &bool, _, cx| {
                            cx.emit(event(*checked));
                        })),
                ),
            )
    }

    fn settings_section_header(
        palette: CadencePalette,
        title: &'static str,
        detail: &'static str,
    ) -> Div {
        div()
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(title),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(13.))
                    .text_color(rgb(palette.text_muted))
                    .child(detail),
            )
    }

    /// The frame around options of which one is always selected.
    fn options(palette: CadencePalette) -> Div {
        div()
            .mt(px(16.))
            .p(px(4.))
            .rounded(tokens::CONTAINER_RADIUS)
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.canvas))
            .flex()
            .gap(px(4.))
    }

    fn player_option(
        id: &'static str,
        icon: CadenceIcon,
        label: &'static str,
        choice: PlayerChoice,
        current: PlayerChoice,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Button {
        let palette = appearance::Appearance::palette(cx);
        Self::option(palette, id, icon, label, choice == current).on_click(cx.listener(
            move |_, _, _, cx| {
                services::AppServices::soloist(cx).update(cx, |soloist, cx| {
                    soloist.choose(choice, cx);
                });
                cx.notify();
            },
        ))
    }

    fn appearance_option(
        &self,
        id: &'static str,
        icon: CadenceIcon,
        label: &'static str,
        preference: ThemePreference,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Button {
        let palette = appearance::Appearance::palette(cx);
        let selected = appearance::Appearance::preference(cx) == preference;
        Self::option(palette, id, icon, label, selected).on_click(cx.listener(
            move |_, _, _, cx| {
                cx.emit(SettingsEvent::SetTheme(preference));
            },
        ))
    }

    fn option(
        palette: CadencePalette,
        id: &'static str,
        icon: CadenceIcon,
        label: &'static str,
        selected: bool,
    ) -> gpui_kit::base::Button {
        let color = if selected {
            palette.text_primary
        } else {
            palette.text
        };
        components::button(palette, id)
            .h(px(40.))
            .flex_1()
            .gap(px(8.))
            .rounded(tokens::CONTROL_RADIUS)
            .when(selected, |option| {
                option
                    .bg(rgb(palette.selected))
                    .aria_label(format!("{label}, selected"))
            })
            .text_size(px(14.))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(rgb(color))
            .when(!selected, |option| {
                option.hover(|style| style.bg(rgb(palette.surface_hover)))
            })
            .child(components::icon(icon, 15., color))
            .child(label)
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page(window, cx)
    }
}
