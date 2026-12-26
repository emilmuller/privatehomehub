//! The computers that the assistant can work on, in the settings: this one, the others of this person, and how another
//! one is added. On a computer without the app, a small helper stands in for it.

use std::{io, time::Duration};

use gpui_kit::component::input::{OtpEvent, OtpState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Task, Window, div, px};
use hub_app::{Account, Loaded, Section, failure, keep_in, on_change, online, rename_device_button, words::ago};
use hub_client::{
    Choosing,
    protocol::{
        ai::computers::KnownComputer,
        arrival::{ARRIVING, ArrivingComputer},
    },
};
use hub_local::Folders;
use hub_ui::{
    ActiveStyle, Asked, Button, Card, CodeField, Copyable, Icon, Kind, Notice, StyledText, Sure, Tone, close_dialog,
    on_off, open_dialog, page, row, section, smooth,
};
use uuid::Uuid;

use crate::{
    assistant::Assistant,
    hands::{self, Hands},
};

pub const COMPUTERS: Section =
    Section::new("ai-computers", "Computers", Icon::Laptop, |window, cx| Computers::of(window, cx).into()).setting();

const EVERY_CHAT: &str = "Use in every chat";
const SHARE: &str = "Use from my other devices";

/// A helper that was closed again leaves without a word.
const LOOKS_AGAIN: Duration = Duration::from_secs(20);

struct Computers {
    assistant: Entity<Assistant>,
    arriving: Loaded<Vec<ArrivingComputer>>,
    trouble: Option<SharedString>,
    _looks: Task<()>,
}

impl Computers {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |_, cx| Self::new(cx))
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let assistant = Assistant::listening(cx);
        cx.observe(&assistant, |_, _, cx| cx.notify()).detach();
        on_change(cx, &[ARRIVING], |this, cx| this.load(cx));
        let looks = cx.spawn(async move |this, cx| {
            loop {
                let told = this.update(cx, |this: &mut Self, cx| this.load(cx));
                if told.is_err() {
                    return;
                }
                cx.background_executor().timer(LOOKS_AGAIN).await;
            }
        });
        Self { assistant, arriving: Loaded::Loading, trouble: None, _looks: looks }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let arriving = async move { session.arriving_computers().await };
        Loaded::fetch(cx, |this: &mut Self| &mut this.arriving, arriving);
    }

    fn change(&mut self, act: impl FnOnce(&Folders) -> io::Result<()>, cx: &mut Context<Self>) {
        let folders = Hands::of_the_ai(cx).read(cx).folders.clone();
        let trouble = act(&folders).err();
        self.trouble = trouble.map(|error| format!("Couldn't save this setting: {error}").into());
        cx.notify();
    }

    fn sign_out(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.sign_out_device(id).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn ask_remove(&self, computer: &KnownComputer, window: &mut Window, cx: &mut Context<Self>) {
        let (this, id) = (cx.weak_entity(), computer.id);
        let title = format!("Remove “{}”?", computer.name);
        let words = "The assistant can no longer work there. Files and folders on that computer stay as they are.";
        let act = move |cx: &mut App| drop(this.update(cx, |this, cx| this.sign_out(id, cx)));
        Sure::lose(title, words, "Remove", act, window, cx);
    }

    fn this_one(&self, cx: &mut Context<Self>) -> Card {
        let color = cx.style().colors.text_secondary;
        let folders = Hands::of_the_ai(cx).read(cx).folders.clone();
        let this = cx.weak_entity();
        let every_chat = on_off("every-chat", EVERY_CHAT, folders.is_for_every_chat(), cx, move |is_on, _, cx| {
            let _ = this.update(cx, |this, cx| this.change(|folders| folders.let_every_chat(is_on), cx));
        });
        let this = cx.weak_entity();
        let share = on_off("share", SHARE, folders.is_shared(), cx, move |is_on, _, cx| {
            let _ = this.update(cx, |this, cx| this.change(|folders| folders.share(is_on), cx));
        });
        let every_chat_words = "Create files and run Python in any chat, in a separate folder for each. The assistant \
                                asks before it runs a command that changes something.";
        let share_words = "Choose folders on this computer from any device you're signed in to, and let the assistant \
                           work in them.";
        let front = |icon: Icon| icon.size(px(24.)).text_color(color);
        let every_chat =
            row(front(Icon::Assistant), EVERY_CHAT, every_chat_words, vec![every_chat.into_any_element()], true, cx);
        let share = row(front(Icon::Laptop), SHARE, share_words, vec![share.into_any_element()], false, cx);
        Card::new().flush().child(every_chat).child(share)
    }

    fn others(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let here = hands::here(cx);
        let all = self.assistant.read(cx).computers().ready()?.clone();
        let others: Vec<_> = all.into_iter().filter(|computer| computer.id != here).collect();
        let rows = others.iter().enumerate().map(|(index, computer)| self.other(computer, index == 0, cx));
        let rows = rows.collect::<Vec<_>>();
        (!rows.is_empty()).then(|| {
            section("Your other computers", "Choose one when you create a project or open a folder.", cx)
                .child(Card::new().flush().children(rows))
                .into_any_element()
        })
    }

    fn other(&self, computer: &KnownComputer, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let state = match computer.is_on {
            true => "On".to_owned(),
            false => format!("Off or not connected, last active {}", ago(computer.last_seen_at)),
        };
        let mut words = vec![computer.about.system.clone(), state];
        if !computer.about.is_shared {
            words.push(format!("To use it, turn on “{SHARE}” there"));
        }
        words.extend(computer.about.strength());
        words.extend(Some(shown(&computer.about.programs)).filter(|programs| !programs.is_empty()));
        words.retain(|word| !word.is_empty());
        let color = if computer.is_on { c.accent_text } else { c.text_tertiary };
        let rename = rename_device_button(computer.id, computer.name.clone()).into_any_element();
        // The app there is a device like any other. The helper is only for this.
        let remove = computer.is_helper.then(|| {
            let known = computer.clone();
            Button::new(SharedString::from(computer.id.to_string()), "Remove")
                .kind(Kind::Danger)
                .on_click(cx.listener(move |this, _, window, cx| this.ask_remove(&known, window, cx)))
                .into_any_element()
        });
        let front = Icon::Laptop.size(px(24.)).text_color(color);
        row(
            front,
            computer.name.clone(),
            words.join(" · "),
            std::iter::once(rename).chain(remove).collect(),
            is_first,
            cx,
        )
        .into_any_element()
    }

    /// Those that ask for it on the network right now, and how others get to ask.
    fn arriving(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let color = cx.style().colors.accent_text;
        let arriving = self.arriving.ready().map(Vec::as_slice).unwrap_or_default();
        let rows = arriving.iter().enumerate().map(|(index, computer)| {
            let one = computer.clone();
            let connect = Button::new(("connect", index), "Connect")
                .primary()
                .on_click(cx.listener(move |_, _, window, cx| connect(&one, window, cx)));
            let front = Icon::Laptop.size(px(24.)).text_color(color);
            let words = format!("{}, ready to connect", system(&computer.platform));
            row(front, computer.name.clone(), words, vec![connect.into_any_element()], index == 0, cx)
        });
        let rows = rows.collect::<Vec<_>>();
        let command = hub_release::helper_command();
        let words = match (&command, rows.is_empty()) {
            (None, true) => return None,
            (None, false) => "Found on your network.",
            (Some(_), true) => {
                "On Windows, sign in to the app there. On a Mac or Linux computer, run this command in the terminal, and \
                 the computer appears here."
            }
            (Some(_), false) => "Found on your network. To add another Mac or Linux computer, run this command there.",
        };
        let command = command.map(|command| Card::new().flush().child(Copyable::new("helper", "Command", command)));
        let rows = (!rows.is_empty()).then(|| Card::new().flush().children(rows));
        let all = section("Add a computer", words, cx);
        Some(all.child(smooth("found").children(rows)).children(command).into_any_element())
    }
}

/// Such as `Xcode 26.2, swift, git`. Only what says what the computer is good for.
fn shown(programs: &[String]) -> String {
    const TELLING: [&str; 14] = [
        "swift", "flutter", "adb", "node", "bun", "python3", "cargo", "go", "java", "dotnet", "docker", "godot",
        "blender", "git",
    ];
    let is_telling = |program: &&String| program.starts_with("Xcode") || TELLING.contains(&program.as_str());
    programs.iter().filter(is_telling).cloned().collect::<Vec<_>>().join(", ")
}

fn system(platform: &str) -> &str {
    match platform {
        "windows" => "Windows",
        "macos" => "Mac",
        "linux" => "Linux",
        other => other,
    }
}

impl Render for Computers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let here = "The work continues when you close the app on your other devices.";
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(smooth("trouble").in_gap(px(10.)).children(trouble))
            .child(section("This computer", here, cx).child(self.this_one(cx)))
            .child(smooth("others").in_gap(px(10.)).children(self.others(cx)))
            .child(smooth("arriving").in_gap(px(10.)).children(self.arriving(cx)));
        page("computers", "Computers", "Where the assistant can create files and run programs for you.", body, cx)
    }
}

/// Asks for the code that the other computer shows.
struct Connecting {
    computer: ArrivingComputer,
    code: Entity<OtpState>,
    choosing: Option<Choosing>,
    is_busy: bool,
    wrong: usize,
    problem: Option<SharedString>,
}

const DIGITS: usize = 6;

fn connect(computer: &ArrivingComputer, window: &mut Window, cx: &mut App) {
    let computer = computer.clone();
    let title = format!("Connect “{}”", computer.name);
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| Connecting::new(computer, window, cx));
        let focus = gpui_kit::Focusable::focus_handle(view.read(cx).code.read(cx), cx);
        Asked::focused(view, focus)
    };
    open_dialog(title, px(460.), make, window, cx);
}

impl Connecting {
    fn new(computer: ArrivingComputer, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| OtpState::new(DIGITS, window, cx));
        cx.subscribe_in(&code, window, |this, code, event: &OtpEvent, window, cx| {
            if let OtpEvent::Complete = event {
                let typed = code.read(cx).value().to_string();
                this.typed(typed, window, cx);
            }
        })
        .detach();
        let (session, id) = (Account::session(cx), computer.id);
        let chosen = online(cx, async move { session.choose_computer(id).await });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            this.update(cx, |this, cx| {
                match chosen {
                    Ok(choosing) => this.choosing = Some(choosing),
                    Err(error) => this.problem = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        // Whoever closes this can begin again, with another code.
        cx.on_release(|this, cx| {
            if let Some(choosing) = this.choosing.take() {
                online(cx, async move { drop(choosing.leave().await) }).detach();
            }
        })
        .detach();
        Self { computer, code, choosing: None, is_busy: false, wrong: 0, problem: None }
    }

    fn typed(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        // It shows no code yet, so nobody can have read it.
        let Some(choosing) = &self.choosing else { return };
        if !choosing.is_code(&code) {
            self.wrong += 1;
            self.problem = Some(format!("Wrong code. Check it on “{}”.", self.computer.name).into());
            self.code.update(cx, |code, cx| code.set_value("", window, cx));
            return cx.notify();
        }
        let Some(choosing) = self.choosing.take() else { return };
        (self.is_busy, self.problem) = (true, None);
        let allowed = online(cx, async move { choosing.allow().await });
        cx.spawn_in(window, async move |this, cx| {
            let allowed = allowed.await;
            this.update_in(cx, |this, window, cx| match allowed {
                Ok(()) => close_dialog(window, cx),
                Err(error) => {
                    (this.is_busy, this.problem) = (false, Some(failure(&error, cx)));
                    cx.notify();
                }
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for Connecting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = format!(
            "Enter the code shown on “{}”. The assistant can then work in folders you choose there, and run programs.",
            self.computer.name
        );
        let field = CodeField::new(&self.code, "Code").error(self.problem.clone(), self.wrong).busy(self.is_busy);
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(div().flex().justify_center().child(field))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx))),
            )
    }
}
