//! What the AI knows and what it may do, in the settings. People can see all of it and change it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Subscription, Window, div, px};
use hub_app::{
    ASSISTANT_MAY, Account, Loaded, Part, Section, failure, go_to, keep_in, on_change, online,
    words::{ago, capital},
};
use hub_client::{
    Error,
    protocol::{
        Audience,
        ai::{AiEvent, Permission, Skill, SkillGoBack, SkillName, SkillVersion},
        wiki::{NewWikiMemo, WikiMemo},
    },
};
use hub_elements_ui::links::safe_links;
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, Kind, Notice, Segmented, StyledText, Tone, heading, page, pt, row,
};
use uuid::Uuid;

use crate::{
    assistant::Assistant,
    autonomy::HowMuch,
    jobs::{edges, nothing},
    look,
    naming::Naming,
};

pub const MIND: Section =
    Section::new(ASSISTANT_MAY, "Assistant", Icon::Assistant, |window, cx| Mind::of(window, cx).into())
        .setting()
        .parts(&[
            Part::of("Autonomy", Icon::Shield).entered(|window, cx| Mind::enter(PERMISSIONS, window, cx)),
            Part::of("Permissions", Icon::Shield).entered(|window, cx| Mind::enter(PERMISSIONS, window, cx)),
            Part::of("Memories", Icon::Notes).entered(|window, cx| Mind::enter(MEMORY, window, cx)),
            Part::of("Skills", Icon::Idea).entered(|window, cx| Mind::enter(MEMORY, window, cx)),
        ]);

pub struct Mind {
    part: usize,
    skills: Loaded<Vec<Skill>>,
    memos: Loaded<Vec<WikiMemo>>,
    how_much: Entity<HowMuch>,
    permissions: Loaded<Vec<Permission>>,
    skill: Option<Open>,
    new_memo: Entity<InputState>,
    trouble: Option<gpui_kit::SharedString>,
    naming: Entity<Naming>,
    _typing: Subscription,
}

/// The skill somebody reads.
struct Open {
    name: SkillName,
    text: Entity<TextViewState>,
    history: Loaded<Vec<SkillVersion>>,
}

const PARTS: [&str; 2] = ["Permissions", "Memory"];
const PERMISSIONS: usize = 0;
const MEMORY: usize = 1;

impl Mind {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn enter(part: usize, window: &mut Window, cx: &mut App) {
        Self::of(window, cx).update(cx, |this, cx| this.show(part, cx));
    }

    fn show(&mut self, part: usize, cx: &mut Context<Self>) {
        (self.part, self.skill, self.trouble) = (part, None, None);
        cx.notify();
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_memo = cx.new(|cx| InputState::new(window, cx).placeholder("Add a memory"));
        let typing = cx.subscribe_in(&new_memo, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.remember(window, cx);
            }
        });
        let mut this = Self {
            part: PERMISSIONS,
            skills: Loaded::Loading,
            memos: Loaded::Loading,
            how_much: cx.new(|cx| HowMuch::new(true, cx)),
            permissions: Loaded::Loading,
            skill: None,
            new_memo,
            trouble: None,
            naming: cx.new(|cx| Naming::new(window, cx)),
            _typing: typing,
        };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| match event {
            AiEvent::Reload => this.load(cx),
            AiEvent::SkillsChanged => this.load_skills(cx),
            _ => {}
        })
        .detach();
        on_change(cx, &["wiki"], |this, cx| this.load_memos(cx));
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.load_skills(cx);
        self.load_memos(cx);
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.permissions, async move { ai.permissions().await });
    }

    fn load_memos(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let memos = async move { session.wiki_memos(Audience::Private, None).await };
        Loaded::fetch(cx, |this: &mut Self| &mut this.memos, memos);
    }

    fn load_skills(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.skills().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(skills) => {
                        this.skills = Loaded::Ready(skills);
                        // The AI may have changed the one that is being read.
                        if let Some(name) = this.skill.take().map(|open| open.name) {
                            this.read(name, cx);
                        }
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.skills.ready().is_none() {
                            this.skills = Loaded::Failed(words);
                        }
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Does something on the hub. What changes comes back as news from there.
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                if this.trouble.is_some() {
                    // What was shown ahead of the hub may not be true.
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.new_memo.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.new_memo.update(cx, |state, cx| state.set_value("", window, cx));
        let session = Account::session(cx);
        let memo = NewWikiMemo { of: Audience::Private, text };
        self.ask(async move { session.add_wiki_memo(&memo).await.map(drop) }, cx);
    }

    fn forget(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.memos {
            all.retain(|memo| memo.id != id);
        }
        let session = Account::session(cx);
        self.ask(async move { session.forget_wiki_memo(Audience::Private, id).await }, cx);
    }

    fn take(&mut self, key: String, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.permissions {
            all.retain(|permission| permission.key != key);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.take_permission(&key).await }, cx);
    }

    fn find(&self, name: &SkillName) -> Option<&Skill> {
        self.skills.ready()?.iter().find(|skill| skill.name == *name)
    }

    fn read(&mut self, name: SkillName, cx: &mut Context<Self>) {
        let Some(skill) = self.find(&name) else {
            self.skill = None;
            return;
        };
        let words = plain_links(&skill.text);
        let text = cx.new(|cx| TextViewState::markdown(&words, cx));
        self.skill = Some(Open { name: name.clone(), text, history: Loaded::Loading });
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { (ai.skill_history(&name).await, name) });
        cx.spawn(async move |this, cx| {
            let (answer, name) = answer.await;
            this.update(cx, |this, cx| {
                let history = match answer {
                    Ok(history) => Loaded::Ready(history),
                    Err(error) => Loaded::Failed(failure(&error, cx)),
                };
                if let Some(open) = this.skill.as_mut().filter(|open| open.name == name) {
                    open.history = history;
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn trouble(&self) -> Option<AnyElement> {
        let words = self.trouble.clone()?;
        Some(Notice::new(Tone::Caution, "Something went wrong").text(words).into_any_element())
    }

    fn knowledge(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let skills = self.skills.show(cx, |all| {
            if all.is_empty() {
                return nothing(
                    Icon::Idea,
                    "No skills yet",
                    "Your assistant saves a skill when it learns how to do something for you.",
                    cx,
                );
            }
            let rows = all.iter().enumerate().map(|(index, skill)| {
                let name = skill.name.clone();
                let whose = if name.shared { Icon::People } else { Icon::Lock };
                div()
                    .id(("skill", index))
                    .map(|this| edges(this, index == 0, index + 1 == all.len(), &style))
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.read(name.clone(), cx)))
                    .child(row(
                        Icon::Idea.size(px(20.)).text_color(c.accent_text),
                        capital(&skill.name.name),
                        skill.about.clone(),
                        vec![
                            whose.size(px(14.)).text_color(c.text_tertiary).into_any_element(),
                            Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary).into_any_element(),
                        ],
                        index == 0,
                        cx,
                    ))
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        });
        let memos = self.memos.show(cx, |all| {
            let rows = all.iter().map(|memo| {
                let id = memo.id;
                let when = capital(&ago(memo.at));
                let when =
                    if memo.pages.is_empty() { when } else { format!("{when} · Also in {}", memo.pages.join(", ")) };
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(44.))
                    .pl(px(20.))
                    .pr(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c.divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).line_height(pt(20.)).child(memo.text.clone()))
                            .child(div().text_caption(&style).child(when)),
                    )
                    .child(
                        Button::icon_only(("forget", id.as_u64_pair().1), Icon::Close, "Delete memory")
                            .on_click(cx.listener(move |this, _, _, cx| this.forget(id, cx))),
                    )
            });
            let field = Field::new(&self.new_memo, "Add a memory").bare();
            Card::new()
                .flush()
                .children(rows.collect::<Vec<_>>())
                .child(div().px(px(20.)).py(px(12.)).child(field))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(12.))
                    .child(
                        heading(
                            "Private memories",
                            "Only you and your assistant can see these. Shared memories are in the wiki, under Memories.",
                            cx,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(Button::new("open-wiki", "Open wiki").on_click(|_, _, cx| go_to("wiki", cx))),
            )
            .child(memos)
            .child(div().h(px(10.)))
            .child(heading("Skills", "Instructions your assistant writes for itself and keeps improving.", cx))
            .child(skills)
            .into_any_element()
    }

    fn open_skill(&self, open: &Open, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let skill = self.find(&open.name)?;
        let whose = if skill.name.shared { "Everyone at home" } else { "Private" };
        let about = format!("{whose} · Edited {}", ago(skill.changed_at));
        let text = safe_links(TextView::new(&open.text))
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style))
            .text_color(c.text);
        let removed = skill.name.clone();
        let history = open.history.show(cx, |all| {
            let rows = all.iter().enumerate().map(|(index, version)| {
                let to = SkillGoBack { skill: open.name.clone(), version: version.id };
                let actions = if index == 0 {
                    Vec::new()
                } else {
                    let back = Button::new(("back", index), "Restore").on_click(cx.listener(move |this, _, _, cx| {
                        let (ai, to) = (Account::session(cx).ai(), to.clone());
                        this.ask(async move { ai.skill_go_back(&to).await }, cx);
                    }));
                    vec![back.into_any_element()]
                };
                let why = if version.why.is_empty() { "Created" } else { &version.why };
                let front = Icon::History.size(px(16.)).text_color(c.text_tertiary);
                row(front, why.to_owned(), capital(&ago(version.skill.changed_at)), actions, index == 0, cx)
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        });
        let page = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(Button::icon_only("all", Icon::Back, "Back").on_click(cx.listener(|this, _, _, cx| {
                        this.skill = None;
                        cx.notify();
                    })))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_subtitle(&style).truncate().child(capital(&skill.name.name)))
                            .child(div().text_caption(&style).child(about)),
                    )
                    .child(Button::new("remove-skill", "Remove").kind(Kind::Danger).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let (ai, name) = (Account::session(cx).ai(), removed.clone());
                            this.skill = None;
                            this.ask(async move { ai.remove_skill(&name).await }, cx);
                        },
                    ))),
            )
            .child(Card::new().child(text))
            .child(heading("Version history", "Restore any earlier version.", cx))
            .child(history);
        Some(page.into_any_element())
    }

    /// Everything it may do.
    fn may(&self, cx: &Context<Self>) -> AnyElement {
        let autonomy = "How much your assistant does without being asked. Even at the highest level, it asks before \
                        writing to people outside your home, paying for something, unlocking a door or deleting \
                        something permanently.";
        let always = "Your assistant asks before it shares anything private. Permissions you choose to always allow are \
                      listed here.";
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading("Autonomy", autonomy, cx))
            .child(self.how_much.clone())
            .child(div().h(px(10.)))
            .child(heading("Always allowed", always, cx))
            .child(self.allowed(cx))
            .into_any_element()
    }

    fn allowed(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        self.permissions.show(cx, |all| {
            if all.is_empty() {
                let none =
                    div().text_body(&style).text_color(style.colors.text_secondary).child("No saved permissions");
                return Card::new().child(none).into_any_element();
            }
            let rows = all.iter().enumerate().map(|(index, permission)| {
                let key = permission.key.clone();
                let take = Button::new(("take", index), "Remove")
                    .on_click(cx.listener(move |this, _, _, cx| this.take(key.clone(), cx)));
                row(
                    Icon::Shield.size(px(20.)).text_color(style.colors.accent_text),
                    permission.about.clone(),
                    format!("Allowed {}", ago(permission.created_at)),
                    vec![take.into_any_element()],
                    index == 0,
                    cx,
                )
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        })
    }
}

impl Render for Mind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let parts = Segmented::new("parts", &PARTS, self.part, move |part, _, cx| {
            let _ = this.update(cx, |this, cx| this.show(part, cx));
        });
        let shown = match self.part {
            PERMISSIONS => self.may(cx),
            _ => {
                let open = self.skill.as_ref().and_then(|open| self.open_skill(open, cx));
                open.unwrap_or_else(|| self.knowledge(cx))
            }
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.naming.clone())
            .child(div().flex().child(parts))
            .children(self.trouble())
            .child(shown);
        page("mind", "Assistant", "Name, permissions and memory.", body, cx)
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
