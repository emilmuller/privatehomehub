//! One of the skills, in a window beside the settings: what it says, and what it said before.

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, did_not_work, failure, gone, online,
    words::{ago, capital},
};
use hub_client::{
    Error, Session,
    protocol::ai::{AiEvent, Skill, SkillGoBack, SkillName, SkillVersion},
};
use hub_elements_ui::links::safe_links;
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, Notice, StyledText, Tone, close_dialog, dialog_content, open_one_beside,
    row, section, smooth,
};
use uuid::Uuid;

use crate::{assistant::Assistant, look};

/// Opens it, or brings its window to the front.
pub fn open(skill: &Skill, window: &mut Window, cx: &mut App) {
    let whose = if skill.name.shared { "home" } else { "private" };
    let (key, title) = (format!("skill:{whose}:{}", skill.name.name), capital(&skill.name.name));
    let skill = skill.clone();
    let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| SkillWindow::new(skill, cx));
    open_one_beside(key, title, px(620.), make, window, cx);
}

/// Removes it. Like every earlier version of it, it can come back.
pub fn remove(name: SkillName, cx: &mut App) {
    let ai = Account::session(cx).ai();
    let answer = online(cx, async move {
        let version = ai.skill_history(&name).await?.first().map(|version| version.id);
        ai.remove_skill(&name).await?;
        Ok::<_, Error>((name, version))
    });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok((skill, Some(version))) => {
                let to = SkillGoBack { skill, version };
                gone("Skill removed", async move |session: Session| session.ai().skill_go_back(&to).await, cx);
            }
            Ok(_) => {}
            Err(error) => did_not_work("The skill wasn't removed.", &error, cx),
        });
    })
    .detach();
}

struct SkillWindow {
    skill: Skill,
    text: Entity<TextViewState>,
    history: Loaded<Vec<SkillVersion>>,
    trouble: Option<SharedString>,
    is_gone: bool,
}

impl SkillWindow {
    fn new(skill: Skill, cx: &mut Context<Self>) -> Self {
        // The assistant may change it while somebody reads it.
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::SkillsChanged) {
                this.load(cx);
            }
        })
        .detach();
        let text = written(&skill, cx);
        let mut this = Self { skill, text, history: Loaded::Loading, trouble: None, is_gone: false };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (ai, name) = (Account::session(cx).ai(), self.skill.name.clone());
        let answer = online(cx, async move {
            let skills = ai.skills().await?;
            let history = ai.skill_history(&name).await?;
            Ok::<_, Error>((skills.into_iter().find(|skill| skill.name == name), history))
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok((Some(skill), history)) => {
                        if skill.text != this.skill.text {
                            this.text = written(&skill, cx);
                        }
                        (this.skill, this.history) = (skill, Loaded::Ready(history));
                    }
                    Ok((None, _)) => this.is_gone = true,
                    Err(error) if this.history.ready().is_none() => {
                        this.history = Loaded::Failed(failure(&error, cx));
                    }
                    Err(_) => {}
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn restore(&mut self, version: Uuid, cx: &mut Context<Self>) {
        let (ai, to) = (Account::session(cx).ai(), SkillGoBack { skill: self.skill.name.clone(), version });
        let answer = online(cx, async move { ai.skill_go_back(&to).await });
        self.trouble = None;
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

fn written(skill: &Skill, cx: &mut App) -> Entity<TextViewState> {
    let words = plain_links(&skill.text);
    cx.new(|cx| TextViewState::markdown(&words, cx))
}

impl Render for SkillWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_gone {
            close_dialog(window, cx);
        }
        let style = cx.style();
        let whose = if self.skill.name.shared { "Everyone at home" } else { "Private" };
        let about = format!("{whose} · Edited {}", ago(self.skill.changed_at));
        let text = safe_links(TextView::new(&self.text))
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_reading(&style)
            .text_color(style.colors.text);
        let history = self.history.show(cx, |all| {
            let rows = all.iter().enumerate().map(|(index, version)| {
                let id = version.id;
                let origin = version.learned_in.map(|chat| {
                    Button::icon_only(("origin", index), Icon::Comment, "Open chat")
                        .on_click(move |_, _, cx| crate::show(chat, cx))
                        .into_any_element()
                });
                let restore = (index > 0).then(|| {
                    Button::new(("back", index), "Restore")
                        .on_click(cx.listener(move |this, _, _, cx| this.restore(id, cx)))
                        .into_any_element()
                });
                let why = if version.why.is_empty() { "Created" } else { &version.why };
                let front = Icon::History.size(px(16.)).text_color(style.colors.text_tertiary);
                let when = capital(&ago(version.skill.changed_at));
                row(front, why.to_owned(), when, origin.into_iter().chain(restore).collect(), index == 0, cx)
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        });
        let name = self.skill.name.clone();
        let remove =
            Button::new("remove-skill", "Remove").kind(Kind::Danger).on_click(move |_, _, cx| remove(name.clone(), cx));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).child(self.skill.about.clone()))
                            .child(div().text_caption(&style).child(about)),
                    )
                    .child(remove),
            )
            .child(smooth("trouble").in_gap(px(14.)).children(trouble))
            .child(Card::new().child(text))
            .child(section("Version history", "Restore any earlier version.", cx).child(history));
        dialog_content(content, window, cx)
    }
}

/// `[[name]]` and `[[name|words]]` as emphasised words.
fn plain_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[[") {
        out.push_str(before);
        let Some((link, more)) = after.split_once("]]") else {
            out.push_str("[[");
            rest = after;
            continue;
        };
        out.push_str(&format!("**{}**", link.rsplit('|').next().unwrap_or(link).trim()));
        rest = more;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_become_words() {
        assert_eq!(plain_links("The [[garden]] and [[Anna|her]] plants [["), "The **garden** and **her** plants [[");
    }
}
