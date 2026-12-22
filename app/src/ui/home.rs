use super::*;

impl Telinha {
    pub(super) fn home(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = f32::from(window.viewport_size().width);
        let padding = if width < 1040. { 40. } else { 80. };
        let logo_size = if width < 1040. { 160. } else { 192. };
        let can_join = !self.auth_busy && RoomCode::from_input(&self.input).is_ok();
        let mut content = div().flex().flex_col().gap_6().max_w(px(580.));
        if self.account.is_some() {
            content = content.child(self.call_panel(cx));
        } else {
            content = content
                .child(heading(tr!(home.title)))
                .child(
                    div()
                        .text_size(px(16.))
                        .line_height(px(25.))
                        .text_color(rgb(MUTED))
                        .child(tr!(home.intro)),
                )
                .child(
                    div().pt_6().flex().child(
                        discord_button(if self.auth_busy {
                            tr!(account.connecting)
                        } else {
                            tr!(home.discord_login)
                        })
                        .when(self.auth_busy, |button| {
                            button.opacity(0.65).cursor_default()
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))),
                    ),
                );
        }
        let footer = div()
            .h(px(112.))
            .flex_shrink_0()
            .px(px(padding))
            .border_t_1()
            .border_color(rgb(LINE))
            .flex()
            .items_center()
            .gap_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(tr!(home.enter_code)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.code_boxes(true, cx))
                            .child(
                                quiet_button("paste", tr!(home.paste))
                                    .ml_2()
                                    .on_click(cx.listener(|this, _, _, cx| this.paste(cx))),
                            )
                            .child(
                                button("join", tr!(home.join), false)
                                    .when(!can_join, |button| button.opacity(0.45).cursor_default())
                                    .when(can_join, |button| {
                                        button.on_click(cx.listener(|this, _, _, cx| this.join(cx)))
                                    }),
                            ),
                    ),
            )
            .child(div().flex_1())
            .child(
                button("create", tr!(home.create), false)
                    .when(self.auth_busy, |button| button.opacity(0.45))
                    .on_click(cx.listener(|this, _, _, cx| this.connect(RoomCode::generate(), cx))),
            );
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("home-main")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(padding))
                    .py_8()
                    .flex()
                    .items_center()
                    .gap(px(56.))
                    .child(div().flex_1().min_w_0().my_auto().child(content))
                    .child(
                        div()
                            .w(px(logo_size + 24.))
                            .flex_shrink_0()
                            .my_auto()
                            .flex()
                            .justify_center()
                            .child(crate::home_logo::home_logo(logo_size)),
                    ),
            )
            .child(footer)
            .into_any_element()
    }

    fn call_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, subtitle) = if let Some(error) = &self.call_error {
            (tr!(home.missing_call).to_owned(), error.clone())
        } else {
            match &self.call_status {
                Some(CallStatus::InCall { call }) => (
                    format!("# {}", call.channel_name),
                    tr!(home.ready, server = call.guild_name),
                ),
                Some(CallStatus::Multiple { .. }) => (
                    tr!(home.choose_call).into(),
                    tr!(home.multiple_calls).into(),
                ),
                Some(CallStatus::Waiting) => {
                    (tr!(home.join_discord).into(), tr!(home.waiting).into())
                }
                Some(CallStatus::Unavailable {
                    reason: CallUnavailable::NotInstalled,
                }) => (tr!(home.invite_bot).into(), tr!(home.install_help).into()),
                Some(CallStatus::Unavailable {
                    reason: CallUnavailable::Disabled,
                }) => (tr!(home.manual_title).into(), tr!(home.manual_help).into()),
                _ => (tr!(home.searching).into(), tr!(home.search_help).into()),
            }
        };
        let mut content = div().flex().flex_col().gap_5().child(heading(title)).child(
            div()
                .text_size(px(16.))
                .line_height(px(25.))
                .text_color(rgb(MUTED))
                .child(subtitle),
        );
        match &self.call_status {
            Some(CallStatus::InCall { call }) => {
                let target = call.clone();
                let mut peers = div().flex().items_center().gap_2();
                for peer in call.participants.iter().take(5) {
                    peers =
                        peers.child(self.avatar(Some(&peer.avatar_url), &peer.display_name, 28.));
                }
                content = content
                    .child(
                        peers.child(
                            div()
                                .ml_1()
                                .text_sm()
                                .text_color(rgb(MUTED))
                                .child(tr!(home.call_count, count = call.participants.len())),
                        ),
                    )
                    .child(
                        div().flex().child(
                            button_with_icon(
                                "join-found-call",
                                tr!(home.join_call),
                                "icons/arrow.svg",
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.connect_call(target.clone(), cx),
                            )),
                        ),
                    );
            }
            Some(CallStatus::Multiple { calls }) => {
                let mut choices = div()
                    .id("call-choices")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2();
                for (index, call) in calls.iter().enumerate() {
                    let target = call.clone();
                    choices =
                        choices.child(
                            button_with_icon(
                                ("choose-call", index),
                                format!("{} · # {}", call.guild_name, call.channel_name),
                                "icons/arrow.svg",
                                false,
                            )
                            .justify_between()
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.connect_call(target.clone(), cx),
                            )),
                        );
                }
                content = content.child(choices);
            }
            _ => {}
        }
        content =
            content.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(8.))
                            .rounded_full()
                            .bg(rgb(if self.auto_join.enabled { MUTED } else { WARN })),
                    )
                    .child(div().text_sm().text_color(rgb(MUTED)).child(
                        if self.auto_join.enabled {
                            tr!(home.auto_on)
                        } else {
                            tr!(home.auto_off)
                        },
                    ))
                    .child(
                        quiet_button(
                            "auto-join-toggle",
                            if self.auto_join.enabled {
                                tr!(home.pause)
                            } else {
                                tr!(home.resume)
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.auto_join.toggle();
                            cx.notify();
                        })),
                    ),
            );
        if matches!(
            &self.call_status,
            Some(
                CallStatus::Waiting
                    | CallStatus::Unavailable {
                        reason: CallUnavailable::NotInstalled
                    }
            )
        ) {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(tr!(home.server_required)),
                    )
                    .child(
                        quiet_button("install-discord-bot", tr!(home.add_to_server))
                            .px_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.open_url(&this.backend.account.invite_url)
                            })),
                    ),
            );
        }
        content.into_any_element()
    }
}
