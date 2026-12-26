//! Which model the AI uses in a chat. Whoever lives here and is in the chat can choose, out of what the home has set up and
//! pays for, and everybody in the chat hears of it, also in other homes.

use std::{sync::Arc, time::Duration};

use hub_agent::RoomWish;
use hub_live::To;
use hub_messages::{AiRoom, AiTold, AiWish};
use hub_messenger::{Address, AiModels, ChatView, Content};
use hub_protocol::ai::{AiChoice, AiEffort, AiInChat, MODELS};
use hub_web::ApiError;
use uuid::Uuid;

use crate::{ChatAi, may_know, people};

/// An app can know that the AI and somebody else are in a chat before the AI does.
const COMING_IN: Duration = Duration::from_secs(3);

/// What somebody has chosen for a chat, or None for what the home uses there.
pub(crate) enum Choice {
    Model(Option<String>),
    Effort(Option<AiEffort>),
}

impl ChatAi {
    pub(crate) async fn wish(&self, chat: Uuid) -> RoomWish {
        self.0.wishes.lock().await.get(&chat).map(wish_of).unwrap_or_default()
    }

    /// For somebody with an account here. None if they are not in the chat, or the AI is not.
    pub(crate) async fn models_in(&self, chat: Uuid, account: Uuid) -> Option<AiInChat> {
        self.chat_of(chat, account).await?;
        Some(self.0.agents.models_in_room(&self.wish(chat).await))
    }

    pub(crate) async fn choose(&self, id: Uuid, account: Uuid, choice: Choice) -> Result<AiInChat, ApiError> {
        let chat = self.chat_of(id, account).await.ok_or_else(ApiError::not_found)?;
        let known = self.0.rooms.lock().await.get(&id).cloned();
        // One after the other, so that everybody hears last of what counts.
        let mut wishes = self.0.wishes.lock().await;
        let mut wish = wishes.get(&id).cloned().unwrap_or_default();
        let is_another = match choice {
            Choice::Model(model) => {
                let all = self.0.agents.models_in_room(&RoomWish::default()).models;
                let chosen = model.as_ref().map(|name| all.iter().find(|one| one.name == *name));
                if chosen == Some(None) {
                    return Err(ApiError::bad_request("There is no such model"));
                }
                let is_another = wish.model != model;
                wish.at_home = chosen.flatten().is_some_and(|chosen| chosen.at_home);
                wish.model = model;
                is_another
            }
            Choice::Effort(effort) => {
                wish.effort = effort;
                false
            }
        };
        let now = self.0.agents.models_in_room(&wish_of(&wish));
        let news = now.now.model.clone().filter(|_| is_another).map(|model| {
            let by = Address { account, ..self.0.messenger.me() };
            let memory = known.as_ref().map(|known| known.memory).unwrap_or_default();
            wish.told = Some(told(memory, &model, &now));
            news(model, &now, Some(by))
        });
        self.0.messages.save_ai_wish(id, &wish).await.map_err(anyhow::Error::from)?;
        wishes.insert(id, wish);
        if let Some(news) = news {
            self.0.messenger.say(id, news).map_err(anyhow::Error::from)?;
        }
        drop(wishes);

        // With somebody new in the chat, it begins anew when it listens again.
        if let Some(known) = known.filter(|known| may_know(known, &chat)) {
            self.0.agents.wish_changed(self.room(&chat, &known).await?).await?;
        }
        let home = self.0.messenger.me().home;
        for member in people(&chat).filter(|member| member.address.home == home) {
            self.0.live.tell(To::User(member.address.account), MODELS);
        }
        Ok(now)
    }

    /// Lets everybody know who reads what is said, before somebody else than so far does. For when the home uses other models
    /// than before, and for people who came in.
    pub(crate) async fn say_who_reads(&self, chat: &ChatView, known: &AiRoom) -> anyhow::Result<()> {
        let mut wishes = self.0.wishes.lock().await;
        let mut wish = wishes.get(&chat.id).cloned().unwrap_or_default();
        let now = self.0.agents.models_in_room(&wish_of(&wish));
        // Without a model, nobody reads anything.
        let Some(model) = now.now.model.clone().filter(|_| chat.me().is_some()) else { return Ok(()) };
        let told = told(known.memory, &model, &now);
        if wish.told.as_ref() != Some(&told) {
            wish.told = Some(told);
            self.0.messages.save_ai_wish(chat.id, &wish).await?;
            wishes.insert(chat.id, wish);
            self.0.messenger.say(chat.id, news(model, &now, None))?;
        }
        Ok(())
    }

    /// The chat, if this person of this home is in it.
    async fn chat_of(&self, id: Uuid, account: Uuid) -> Option<Arc<ChatView>> {
        let address = Address { account, ..self.0.messenger.me() };
        let is_in = |chat: &&Arc<ChatView>| !chat.gone && people(chat).any(|member| member.address == address);
        let mut view = self.0.messenger.view();
        let view = tokio::time::timeout(COMING_IN, view.wait_for(|view| view.chat(id).filter(is_in).is_some())).await;
        view.ok()?.ok()?.chat(id).cloned()
    }
}

fn told(memory: Uuid, model: &AiChoice, now: &AiInChat) -> AiTold {
    AiTold { memory, model: model.name.clone(), sends_to: now.sends_to.clone() }
}

fn news(model: AiChoice, now: &AiInChat, by: Option<Address>) -> Content {
    let sends_to = now.sends_to.clone();
    let text = match sends_to.as_slice() {
        [] => format!("The assistant uses {}, which runs locally.", model.name),
        all => format!("The assistant uses {}. Messages are sent to {}.", model.name, all.join(", ")),
    };
    Content::AiModels(AiModels { model, sends_to, by, text })
}

fn wish_of(wish: &AiWish) -> RoomWish {
    RoomWish { model: wish.model.clone(), at_home: wish.at_home, effort: wish.effort }
}
