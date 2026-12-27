use super::*;

use chrome::ToolbarEvent;
use router::Router;

/// The window's root: it owns where the listener is, composes the views around
/// the current page, and carries the failures and notices that outlive any one
/// of them. Everything it shows is a view entity of its own.
pub(super) struct Workspace {
    pub(super) router: Router,
    pub(super) last_error: Option<String>,
    /// The banner's current notice. A radio request's notice is answered by a
    /// backend event; every other one carries its own severity and, for a
    /// confirmation, the moment it should dismiss itself.
    pub(super) action_notice: Option<Notice>,
    /// What the last armed dismiss timer may clear. The timer only fires
    /// the dismissal while the generation still matches, so a notice that
    /// arrived later is never closed by an earlier timer.
    pub(super) notice_timer_armed_for: Option<ArmedNotice>,
    /// How many notices have gone up. Keys the banner's arrival animation,
    /// so a notice replacing the one on screen starts its entrance at zero.
    pub(super) notice_generation: usize,
    pub(super) radio_request_id: u64,
    pub(super) pending_radio_request: Option<u64>,
    pub(super) player: Entity<player::Player>,
    pub(super) session: Entity<session::Session>,
    pub(super) library: Entity<library::Library>,
    pub(super) home: Entity<home::HomePage>,
    pub(super) liked_songs: Entity<library_pages::LibraryTracksPage>,
    pub(super) recent: Entity<library_pages::LibraryTracksPage>,
    pub(super) playlists: Entity<library_pages::PlaylistsPage>,
    pub(super) search: Entity<catalog::SearchPage>,
    pub(super) playlist: Entity<catalog::PlaylistPage>,
    pub(super) artist: Entity<catalog::ArtistPage>,
    pub(super) album: Entity<catalog::AlbumPage>,
    pub(super) settings: Entity<settings::Settings>,
    pub(super) sidebar: Entity<sidebar::Sidebar>,
    pub(super) toolbar: Entity<chrome::Toolbar>,
    pub(super) player_bar: Entity<player_bar::PlayerBar>,
    pub(super) queue_drawer: Entity<player_bar::QueueDrawer>,
    pub(super) focus_handle: FocusHandle,
    /// Removed with the view, including subscriptions to process-owned entities.
    _subscriptions: Vec<Subscription>,
    notice_task: Option<gpui_kit::Task<()>>,
    /// The window width from the most recent render. The sidebar observer
    /// uses it to re-derive the tiers while the rail moves.
    last_window_width: f32,
}

impl Workspace {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let preferences = services::AppServices::preferences(cx);
        let focus_handle = cx.focus_handle();
        let focus_lost_subscription = cx.on_focus_lost(window, |this, window, cx| {
            let target = window
                .focus_lost_restore_target(cx)
                .unwrap_or_else(|| this.focus_handle.clone());
            window.focus(&target, cx);
        });
        appearance::Appearance::attach(window, cx);
        let appearance_subscription = cx.observe_window_appearance(window, |this, window, cx| {
            this.update_system_appearance(window, cx);
        });
        // Coming back to the app is when staleness gets noticed. The check
        // costs two head requests behind the staleness window and the
        // rate-limit gate, so it is safe to run on every activation.
        let activation_subscription = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                services::AppServices::library(cx).update(cx, |library, cx| library.revalidate(cx));
                this.revalidate_home_if_shown(cx);
            }
        });
        let mut subscriptions = vec![
            appearance_subscription,
            activation_subscription,
            focus_lost_subscription,
        ];
        window.focus(&focus_handle, cx);
        let player = services::AppServices::player(cx);
        subscriptions.push(cx.subscribe(
            &player,
            |this, _, _: &player::PlaybackUnavailable, cx| {
                this.last_error = Some("Windence backend is busy or not running".to_owned());
                cx.notify();
            },
        ));
        subscriptions.push(
            cx.subscribe(&player, |this, _, _: &player::MusicStarted, cx| {
                if matches!(this.action_notice, Some(Notice::PlaybackStopped(_))) {
                    this.action_notice = None;
                    cx.notify();
                }
            }),
        );
        let soloist = services::AppServices::soloist(cx);
        subscriptions.push(cx.subscribe(
            &soloist,
            |this, soloist, _: &soloist::SoloistChecked, cx| {
                if let Some(warning) = soloist.read(cx).expiry_warning() {
                    this.show_notice(warning, NoticeSeverity::Failure, cx);
                }
                this.offer_soloist(cx);
            },
        ));
        let session = services::AppServices::session(cx);
        subscriptions.push(cx.subscribe_in(
            &session,
            window,
            |this, _, event: &session::SessionEvent, window, cx| {
                this.handle_session_event(event, window, cx)
            },
        ));
        let library = services::AppServices::library(cx);
        subscriptions.push(
            cx.subscribe(&library, |this, _, _: &library::LibraryLoaded, cx| {
                this.last_error = None;
                cx.notify();
            }),
        );
        let backend = services::AppServices::backend(cx);
        let library_page = |section, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| library_pages::LibraryTracksPage::new(section, window, cx))
        };
        let home = cx.new(|cx| home::HomePage::new(backend.clone(), cx));
        let liked_songs = library_page(LibrarySection::LikedSongs, window, cx);
        let recent = library_page(LibrarySection::Recent, window, cx);
        let playlists = cx.new(|cx| library_pages::PlaylistsPage::new(window, cx));
        let search = cx.new(|cx| catalog::SearchPage::new(backend.clone(), cx));
        let playlist = cx.new(|cx| catalog::PlaylistPage::new(backend.clone(), window, cx));
        let artist = cx.new(|cx| catalog::ArtistPage::new(backend.clone(), cx));
        let album = cx.new(|cx| catalog::AlbumPage::new(backend.clone(), cx));
        subscriptions.extend([
            cx.subscribe_in(&home, window, Workspace::handle_page_event),
            cx.subscribe_in(&liked_songs, window, Workspace::handle_page_event),
            cx.subscribe_in(&recent, window, Workspace::handle_page_event),
            cx.subscribe_in(&playlists, window, Workspace::handle_page_event),
            cx.subscribe_in(&search, window, Workspace::handle_page_event),
            cx.subscribe_in(&playlist, window, Workspace::handle_page_event),
            cx.subscribe_in(&artist, window, Workspace::handle_page_event),
            cx.subscribe_in(&album, window, Workspace::handle_page_event),
        ]);
        let settings = cx.new(|cx| settings::Settings::new(window, cx));
        subscriptions.push(cx.subscribe_in(
            &settings,
            window,
            |this, _, event: &settings::SettingsEvent, window, cx| match event {
                settings::SettingsEvent::RequestAppChange => this.request_spotify_app_change(cx),
                settings::SettingsEvent::SetTheme(preference) => {
                    this.set_theme_preference(*preference, window, cx)
                }
                settings::SettingsEvent::SetAutoplay(autoplay) => {
                    // The backend reads this preference from disk, so a
                    // failed save means the toggle would lie about what
                    // playback will actually do.
                    match services::AppServices::set_autoplay(*autoplay, cx) {
                        Some(Ok(())) => {}
                        Some(Err(error)) => {
                            this.last_error =
                                Some(format!("Could not save autoplay preference: {error}"));
                        }
                        None => {
                            this.last_error = Some(
                                "Could not save autoplay preference: settings storage is unavailable"
                                    .to_owned(),
                            );
                        }
                    }
                    cx.notify();
                }
                settings::SettingsEvent::SetReportPlays(report_plays) => {
                    // Like autoplay, the backend reads this from disk. The
                    // listener must be able to trust that "off" sends nothing.
                    match services::AppServices::set_report_plays(*report_plays, cx) {
                        Some(Ok(())) => {}
                        Some(Err(error)) => {
                            this.last_error =
                                Some(format!("Could not save the report plays setting: {error}"));
                        }
                        None => {
                            this.last_error = Some(
                                "Could not save the report plays setting: settings storage is unavailable"
                                    .to_owned(),
                            );
                        }
                    }
                    cx.notify();
                }
            },
        ));
        let sidebar = cx.new(|cx| sidebar::Sidebar::new(preferences.sidebar_collapsed, cx));
        subscriptions.push(cx.observe(&sidebar, |this, _, cx| this.sync_layout(cx)));
        subscriptions.push(cx.subscribe_in(
            &sidebar,
            window,
            |this, _, event: &sidebar::SidebarEvent, window, cx| match event {
                sidebar::SidebarEvent::Navigate(route) => this.navigate(*route, cx),
                sidebar::SidebarEvent::OpenPlaylist { playlist, origin } => {
                    this.load_playlist(playlist.clone(), window, cx);
                    this.open_playlist(*origin, cx);
                }
                sidebar::SidebarEvent::Failed(error) => {
                    this.last_error = Some(error.clone());
                    cx.notify();
                }
            },
        ));
        let toolbar = cx.new(|cx| chrome::Toolbar::new(window, cx));
        subscriptions.push(cx.subscribe(
            &toolbar,
            |this, _, event: &ToolbarEvent, cx| match event {
                ToolbarEvent::QueryChanged(query) => {
                    let query = query.clone();
                    this.search
                        .update(cx, |search, cx| search.set_query(query, cx));
                }
                ToolbarEvent::SubmitSearch => this.submit_search(cx),
                ToolbarEvent::Navigate(route) => this.navigate(*route, cx),
                ToolbarEvent::OpenSettings => this.open_settings(cx),
                ToolbarEvent::Connect => {
                    this.session
                        .update(cx, |session, cx| session.set_connecting(cx));
                    this.authenticate(cx);
                }
                ToolbarEvent::Logout => this.logout(cx),
                ToolbarEvent::MenuOpened => this.close_queue(cx),
            },
        ));
        let player_bar = cx.new(|cx| player_bar::PlayerBar::new(cx));
        subscriptions.push(cx.subscribe(
            &player_bar,
            |this, bar, _: &player_bar::ToggleQueue, cx| {
                if bar.read(cx).queue_open() {
                    this.close_account_menu(cx);
                }
                cx.notify();
            },
        ));
        subscriptions.push(cx.subscribe_in(&player_bar, window, Workspace::handle_page_event));
        let queue_drawer = cx.new(|cx| player_bar::QueueDrawer::new(cx));
        subscriptions.push(cx.subscribe_in(
            &queue_drawer,
            window,
            |this, _, _: &player_bar::CloseQueue, window, cx| {
                this.close_queue(cx);
                this.player_bar
                    .update(cx, |bar, cx| bar.focus_queue_toggle(window, cx));
            },
        ));
        Self {
            router: Router::new(),
            last_error: None,
            action_notice: None,
            notice_timer_armed_for: None,
            notice_generation: 0,
            radio_request_id: 0,
            pending_radio_request: None,
            player,
            session,
            library,
            home,
            liked_songs,
            recent,
            playlists,
            search,
            playlist,
            artist,
            album,
            settings,
            sidebar,
            toolbar,
            player_bar,
            queue_drawer,
            focus_handle,
            _subscriptions: subscriptions,
            notice_task: None,
            last_window_width: 0.,
        }
    }

    fn update_system_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if appearance::Appearance::follow_system(window, cx) {
            cx.notify();
        }
    }

    fn set_theme_preference(
        &mut self,
        preference: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        appearance::Appearance::set_preference(preference, window, cx);
        if let Some(Err(error)) = services::AppServices::set_theme_preference(preference, cx) {
            self.last_error = Some(format!("Could not save appearance preference: {error}"));
        }
        self.close_account_menu(cx);
        cx.notify();
    }

    /// The page for the route the listener is on.
    fn page(&self) -> AnyElement {
        match self.router.route() {
            Route::Home => self.home.clone().into_any_element(),
            Route::LikedSongs => self.liked_songs.clone().into_any_element(),
            Route::Recent => self.recent.clone().into_any_element(),
            Route::Search => self.search.clone().into_any_element(),
            Route::Playlists => self.playlists.clone().into_any_element(),
            Route::Playlist => self.playlist.clone().into_any_element(),
            Route::Artist => self.artist.clone().into_any_element(),
            Route::Album => self.album.clone().into_any_element(),
            Route::Settings => self.settings.clone().into_any_element(),
        }
    }

    /// Offers Soloist once to someone who was signed in before it became the
    /// default. They keep the built-in player unless they take the offer.
    pub(super) fn offer_soloist(&mut self, cx: &mut Context<Self>) {
        let asked = services::AppServices::preferences(cx).player.is_some();
        // The sign-in window asks on its own.
        let signing_in = services::AppServices::onboarding_window(cx).is_some();
        let soloist = services::AppServices::soloist(cx);
        if asked || signing_in || soloist.read(cx).installed() || !self.session.read(cx).is_ready()
        {
            return;
        }
        if soloist.update(cx, |soloist, cx| soloist.choose(PlayerChoice::BuiltIn, cx)) {
            self.set_notice(Notice::SoloistOffer, cx);
        }
    }

    /// Shows a notice that no backend event will resolve. A confirmation
    /// arms a timer that dismisses it; the timer only ever closes the exact
    /// notice it was armed for, so a notice that replaces it is safe.
    pub(super) fn show_notice(
        &mut self,
        message: String,
        severity: NoticeSeverity,
        cx: &mut Context<Self>,
    ) {
        let notice = Notice::Timed(NoticeItem { message, severity });
        self.set_notice(notice, cx);
    }

    /// Puts `notice` up. A confirmation arms a timer carrying its own
    /// generation: when the timer fires it only clears the banner if no
    /// newer notice has gone up since, so a notice that replaced it is safe
    /// even when the words match.
    pub(super) fn set_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.notice_task = None;
        self.notice_timer_armed_for = self
            .notice_timer_armed_for
            .take()
            .filter(|_| notice.auto_dismisses());
        self.notice_generation += 1;
        self.action_notice = Some(notice.clone());
        if notice.auto_dismisses() {
            let armed = ArmedNotice {
                generation: self.notice_generation,
            };
            self.notice_timer_armed_for = Some(armed);
            self.notice_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(NOTICE_CONFIRMATION_LIFETIME)
                    .await;
                this.update(cx, |this, cx| this.dismiss_expired_notice(&armed, cx))
                    .ok();
            }));
        }
        cx.notify();
    }

    /// A timer's callback: clears the banner only for the notice the timer
    /// was armed for. The generation moved on whenever another notice went
    /// up, so an older timer leaves the newcomer alone.
    fn dismiss_expired_notice(&mut self, armed: &ArmedNotice, cx: &mut Context<Self>) {
        if self.notice_generation == armed.generation {
            self.action_notice = None;
            self.notice_timer_armed_for = None;
            self.notice_task = None;
            cx.notify();
        }
    }

    /// The current banner generation, for tests that prove a replacement
    /// notice restarts its entrance.
    #[cfg(test)]
    pub(super) fn read_notice_generation(&self) -> usize {
        self.notice_generation
    }

    fn action_notice_banner(
        &self,
        palette: CadencePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let notice = self.action_notice.as_ref()?;
        let action = matches!(
            notice,
            Notice::PlaybackStopped(StopReason::KeyRefused) | Notice::SoloistOffer
        )
        .then(|| {
            components::settings_button(palette, "set-up-soloist", "Set up Soloist").on_click(
                cx.listener(|this, _, _, cx| {
                    this.action_notice = None;
                    services::AppServices::soloist(cx).update(cx, |soloist, cx| {
                        soloist.choose(PlayerChoice::Soloist, cx);
                    });
                    this.open_settings(cx);
                }),
            )
        });
        Some(components::action_notice_banner(
            palette,
            notice.message(),
            notice.severity(),
            self.notice_generation,
            action,
            cx.listener(|this, _, _, cx| {
                this.action_notice = None;
                this.notice_timer_armed_for = None;
                this.notice_task = None;
                cx.notify();
            }),
        ))
    }

    /// Covers the workspace while there is no signed-in session. The sign-in
    /// window carries the actual flow; this only points at it.
    fn signed_out_scrim(&self, palette: CadencePalette, cx: &mut Context<Self>) -> Option<Div> {
        let state = *self.session.read(cx).state();
        let card = div()
            .p(px(28.))
            .rounded(px(16.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.surface_raised))
            .shadow_lg()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.));
        let card = match state {
            ConnectionState::Ready => return None,
            ConnectionState::Starting | ConnectionState::Connecting => {
                card.child(Spinner::new().large()).child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(palette.text_muted))
                        .child("Connecting to Spotify…"),
                )
            }
            ConnectionState::SetupRequired
            | ConnectionState::AuthorizationRequired
            | ConnectionState::Failed => card
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child("Signed out of Spotify"),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(palette.text_muted))
                        .child("Finish signing in to keep listening."),
                )
                .child(
                    components::pill(palette, "open-sign-in-window", "Open sign-in", true)
                        .h(px(40.))
                        .mt(px(8.))
                        .on_click(cx.listener(|_, _, _, cx| {
                            windows::ensure_onboarding_window(cx);
                        })),
                ),
        };
        Some(
            div()
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::rgba(0x0000_0099))
                .child(card),
        )
    }

    fn app_change_confirmation(&self, palette: CadencePalette, cx: &mut Context<Self>) -> Div {
        chrome::spotify_app_change_confirmation(
            palette,
            self.session.read(cx).profile().is_some(),
            cx.listener(|this, _, _, cx| this.cancel_spotify_app_change(cx)),
            cx.listener(|this, _, _, cx| this.confirm_spotify_app_change(cx)),
        )
    }

    /// Re-derives the layout tiers from the window's last width and the
    /// sidebar's settled width, and pushes the content width to the views
    /// that key on it. Runs on every render and whenever the sidebar moves.
    fn sync_layout(&mut self, cx: &mut Context<Self>) {
        let window_width = self.last_window_width;
        let compact_layout = sidebar_wants_compact_layout(window_width);
        self.sidebar.update(cx, |sidebar, cx| {
            sidebar.set_compact_layout(compact_layout, cx)
        });
        let content = content_width(window_width, self.sidebar.read(cx).target_width());
        self.player_bar
            .update(cx, |bar, cx| bar.set_content_width(content, cx));
        self.toolbar
            .update(cx, |toolbar, cx| toolbar.set_content_width(content, cx));
        self.playlists
            .update(cx, |page, cx| page.set_content_width(content, cx));
        for list in self.track_lists(cx) {
            list.update(cx, |list, cx| list.set_content_width(content, cx));
        }
    }

    /// Every track list the workspace's pages can show.
    fn track_lists(&self, cx: &App) -> Vec<Entity<track_list::TrackList>> {
        vec![
            self.liked_songs.read(cx).track_list_entity(),
            self.recent.read(cx).track_list_entity(),
            self.search.read(cx).track_list_entity(),
            self.playlist.read(cx).track_list_entity(),
            self.artist.read(cx).track_list_entity(),
            self.album.read(cx).track_list_entity(),
        ]
    }
}

// Render derives the window from memory; all I/O stays behind the backend or
// the image cache.
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        self.last_window_width = f32::from(window.viewport_size().width);
        self.sync_layout(cx);
        // While the session is not ready the sign-in window shows this
        // confirmation; rendering it here too would double the modal.
        let app_change_open = self.session.read(cx).app_change_confirmation_open()
            && self.session.read(cx).is_ready();
        let action_notice = self.action_notice_banner(palette, cx);

        let scrim = self.signed_out_scrim(palette, cx);
        let route = self.router.route();
        let back_target = self.router.back_target();
        let error = self.last_error.clone();
        self.toolbar.update(cx, |toolbar, cx| {
            toolbar.show(route, back_target, error, cx)
        });

        div()
            .id("cadence-root")
            .key_context("Cadence")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::open_search))
            .on_action(cx.listener(Self::open_page_search))
            .on_action(cx.listener(Self::close_window))
            .on_action(cx.listener(Self::dismiss_overlay))
            .on_action(cx.listener(Self::toggle_playback))
            .on_action(cx.listener(Self::seek_back))
            .on_action(cx.listener(Self::seek_forward))
            .on_action(cx.listener(Self::seek_start))
            .on_action(cx.listener(Self::seek_end))
            .on_action(cx.listener(Self::volume_up))
            .on_action(cx.listener(Self::volume_down))
            .on_action(cx.listener(Self::volume_mute))
            .on_mouse_move(
                cx.listener(|this, event: &gpui_kit::MouseMoveEvent, window, cx| {
                    this.player.update(cx, |player, cx| {
                        if player.volume_dragging() {
                            player.drag_volume(event.position.x, window, cx);
                        }
                    });
                }),
            )
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(Self::end_volume_drag),
            )
            .on_mouse_up_out(
                gpui_kit::MouseButton::Left,
                cx.listener(Self::end_volume_drag),
            )
            .on_scroll_wheel(cx.listener(|this, _, _, cx| this.close_track_menus(cx)))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(palette.canvas))
            .font_family("Inter")
            .text_color(rgb(palette.text))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.sidebar.clone())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .bg(rgb(palette.surface))
                            .child(self.toolbar.clone())
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_hidden()
                                    .child(self.page()),
                            ),
                    )
                    .when(self.player_bar.read(cx).queue_open(), |root| {
                        root.child(self.queue_drawer.clone())
                    }),
            )
            .child(self.player_bar.clone())
            .when_some(scrim, |root, scrim| root.child(deferred(scrim)))
            .when_some(action_notice, |root, notice| root.child(notice))
            .when(app_change_open, |root| {
                root.child(deferred(self.app_change_confirmation(palette, cx)))
            })
            .when(cfg!(target_os = "windows"), |root| {
                root.child(chrome::windows_traffic_lights())
            })
            .into_any_element()
    }
}
