use super::*;

const OFFICIAL_DISCORD_INVITE: &str = "https://discord.gg/XQp95SCcM";

// The desktop client must never treat a bot authorization or a login URL
// as an invitation to the community.
fn community_invite(value: &str) -> Option<&str> {
    let url = value.trim().split(['?', '#']).next()?.trim_end_matches('/');
    let code = url
        .strip_prefix("https://discord.gg/")
        .or_else(|| url.strip_prefix("https://discord.com/invite/"))?;
    (!code.is_empty()
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then_some(url)
}

pub(super) fn community_button() -> Option<Stateful<Div>> {
    let url =
        community_invite(option_env!("TELINHA_DISCORD_INVITE").unwrap_or(OFFICIAL_DISCORD_INVITE))?;
    Some(
        standard_button("community-discord", false)
            .h(px(38.))
            .px_3()
            .child(icon("icons/people.svg", 17., FG))
            .child(tr!(home.community))
            .child(icon("icons/external.svg", 15., MUTED))
            .on_click(move |_, _, cx| cx.open_url(url)),
    )
}

impl Telinha {
    pub(super) fn home(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = f32::from(window.viewport_size().width);
        let compact = width < 1040. || window.viewport_size().height < px(650.);
        let padding = ((width - 960.) / 2.).max(36.);
        let logo_size = if compact { 148. } else { 182. };
        let main = if self.account.is_some() {
            self.call_panel(cx)
        } else {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_4()
                .child(
                    div()
                        .text_size(px(if compact { 36. } else { 42. }))
                        .line_height(px(50.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!(home.title)),
                )
                .child(
                    div()
                        .max_w(px(480.))
                        .text_size(px(17.))
                        .line_height(px(26.))
                        .whitespace_normal()
                        .text_color(rgb(MUTED))
                        .child(tr!(home.intro)),
                )
                .child(
                    div().pt_3().flex().child(
                        discord_button(if self.auth_busy {
                            tr!(account.connecting)
                        } else {
                            tr!(home.discord_login)
                        })
                        .when(self.auth_busy, disabled_button)
                        .when(!self.auth_busy, |button| {
                            button.on_click(cx.listener(|this, _, _, cx| this.sign_in(cx)))
                        }),
                    ),
                )
                .into_any_element()
        };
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
                    .py_6()
                    .flex()
                    .gap(px(48.))
                    .child(div().flex_1().min_w_0().my_auto().child(main))
                    .child(
                        div()
                            .w(px(logo_size + 64.))
                            .flex_shrink_0()
                            .my_auto()
                            .when(self.holiday, |frame| frame.pt(px(logo_size * 0.43)))
                            .flex()
                            .justify_center()
                            .child(crate::home_logo::home_logo(logo_size, self.holiday)),
                    ),
            )
            .child(self.manual_entry(padding, window, cx))
            .into_any_element()
    }

    fn manual_entry(&self, padding: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let invalid = self
            .input
            .bytes()
            .any(|byte| !CODE_ALPHABET.contains(&byte));
        let error = self
            .code_error
            .as_deref()
            .or(invalid.then_some(tr!(home.code_character)));
        let can_join =
            !self.auth_busy && error.is_none() && RoomCode::from_input(&self.input).is_ok();
        let label = |text: &'static str| {
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        div()
            .px(px(padding))
            .py_6()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .flex()
            .gap_6()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(label(tr!(home.enter_code)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(self.code_field(window, error.is_some(), cx))
                            .child(
                                button_with_icon("paste", tr!(home.paste), "icons/copy.svg", false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        window.focus(&this.entry_focus);
                                        this.paste(cx);
                                    })),
                            )
                            .child(
                                button_with_icon(
                                    "join",
                                    tr!(home.join),
                                    "icons/arrow.svg",
                                    can_join,
                                )
                                .when(!can_join, disabled_button)
                                .when(can_join, |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| this.join(cx)))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(rgb(if error.is_some() { WARN } else { MUTED }))
                            .child(error.unwrap_or(tr!(home.code_help)).to_owned()),
                    ),
            )
            .child(div().w(px(1.)).bg(rgb(LINE)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_3()
                    .child(label(tr!(home.no_invite)))
                    .child(
                        button_with_icon("create", tr!(home.create), "icons/plus.svg", false)
                            .h(px(42.))
                            .when(self.auth_busy, disabled_button)
                            .when(!self.auth_busy, |button| {
                                button
                                    .on_click(cx.listener(|this, _, _, cx| this.connect(None, cx)))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(rgb(MUTED))
                            .child(tr!(home.create_hint)),
                    ),
            )
    }

    // One tab stop for the complete code, grouped just like the invitation.
    fn code_field(&self, window: &Window, error: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let focused = self.entry_focus.is_focused(window);
        let mut row = div()
            .id("room-code")
            .track_focus(&self.entry_focus)
            .focus(focus_style)
            .flex()
            .items_center()
            .justify_center()
            .px_3()
            .h(px(42.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if error { WARN } else { CONTROL_LINE }))
            .bg(rgb(SUNK))
            .cursor_text()
            .font_family(mono())
            .text_size(px(18.));
        for n in 0..CODE_LENGTH {
            if n == 4 || n == 8 {
                row = row.child(div().mx_1().text_color(rgb(MUTED)).child("-"));
            }
            let byte = self.input.as_bytes().get(n).copied();
            let invalid = byte.is_some_and(|b| !CODE_ALPHABET.contains(&b));
            let selected = focused && self.select_all && byte.is_some();
            let active = focused && !self.select_all && self.cursor == n;
            row = row.child(
                div()
                    .id(("code", n))
                    .w(px(17.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(if invalid {
                        WARN
                    } else if byte.is_some() {
                        FG
                    } else {
                        MUTED
                    }))
                    .when(selected, |cell| cell.bg(rgb(FOCUS)).text_color(rgb(STAGE)))
                    .when(active || invalid, |cell| {
                        cell.border_b_2()
                            .border_color(rgb(if invalid { WARN } else { FOCUS }))
                    })
                    .when(
                        focused
                            && !self.select_all
                            && self.cursor == CODE_LENGTH
                            && n + 1 == CODE_LENGTH,
                        |cell| cell.border_r_2().border_color(rgb(FOCUS)),
                    )
                    .child(byte.map_or_else(|| "·".to_owned(), |b| (b as char).to_string()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.cursor = n.min(this.input.len());
                        this.select_all = false;
                        window.focus(&this.entry_focus);
                        cx.notify();
                    })),
            );
        }
        row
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
        let mut content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(heading(title).truncate())
            .child(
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
                    .when(!call.participants.is_empty(), |column| {
                        column.child(
                            peers.child(
                                div()
                                    .ml_1()
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .child(tr!(home.call_count, count = call.participants.len())),
                            ),
                        )
                    })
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
                    .track_scroll(&self.call_list.scroll)
                    .p_1()
                    .flex()
                    .flex_col()
                    .gap_1();
                for (index, call) in calls.iter().enumerate() {
                    let target = call.clone();
                    choices = choices.child(
                        self.call_list.row(index, cx).child(
                            standard_button(("choose-call", index), false)
                                .child(div().flex_1().min_w_0().truncate().child(format!(
                                    "{} · # {}",
                                    call.guild_name, call.channel_name
                                )))
                                .child(icon("icons/arrow.svg", 16., FG))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.connect_call(target.clone(), cx)
                                })),
                        ),
                    );
                }
                content = content.child(choices);
            }
            _ => {}
        }
        let needs_bot = matches!(
            &self.call_status,
            Some(CallStatus::Unavailable {
                reason: CallUnavailable::NotInstalled,
            })
        );
        if needs_bot || matches!(&self.call_status, Some(CallStatus::Waiting)) {
            content = content.child(
                div().flex().child(
                    button_with_icon(
                        "install-discord-bot",
                        tr!(home.add_to_server),
                        "icons/plus.svg",
                        needs_bot,
                    )
                    .child(icon(
                        "icons/external.svg",
                        15.,
                        if needs_bot { STAGE } else { MUTED },
                    ))
                    .on_click(
                        cx.listener(|this, _, _, cx| cx.open_url(&this.backend.account.invite_url)),
                    ),
                ),
            );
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
                        button(
                            "auto-join-toggle",
                            if self.auto_join.enabled {
                                tr!(home.pause)
                            } else {
                                tr!(home.resume)
                            },
                            false,
                        )
                        .h(px(36.))
                        .px_3()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.auto_join.toggle();
                            cx.notify();
                        })),
                    ),
            );
        content.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{OFFICIAL_DISCORD_INVITE, community_invite};

    #[test]
    fn default_community_invite_opens_the_official_server() {
        assert_eq!(
            community_invite(OFFICIAL_DISCORD_INVITE),
            Some("https://discord.gg/XQp95SCcM")
        );
    }

    #[test]
    fn community_links_are_discord_invitations_only() {
        let clean = "https://discord.gg/Abc_123-test";
        assert_eq!(
            community_invite(" https://discord.gg/Abc_123-test/?ref=app "),
            Some(clean)
        );
        let long = "https://discord.com/invite/ABC";
        assert_eq!(community_invite(long), Some(long));
        for invalid in [
            "",
            "https://discord.gg/",
            "https://discord.gg/../test",
            "https://discord.com/oauth2/authorize",
            "http://discord.gg/abc",
            "https://discord.gg.example.org/abc",
            "https://discord.gg/a b",
        ] {
            assert_eq!(community_invite(invalid), None);
        }
    }
}
