use futures::{Stream, StreamExt};
use hub_protocol::{
    RestorePoint,
    activity::ModelRequest,
    ai::{
        AboutToWrite, AiEffort, AiEvent, AiInChat, AiMaySee, AiOffer, AiProvider, AiSettings, AiSpending, AiStatus,
        AiTrouble, AiUses, Answer, Autonomy, AutonomySettings, BeginSignIn, Begun, ChangeWebsite, ChatStep,
        ChooseEffort, ChooseForUse, ChooseLevel, ChooseModel, Content, Conversation, ConversationChange,
        ConversationDetails, FirstWords, Helper, HouseholdAutonomy, Ideas, InView, LetAiSee, LookedAround,
        MyAiSpending, NewConversation, NewMessage, NewTask, Notification, Permission, Preview, Queued, Schedule,
        ScheduleChange, Undone, Website,
        browser::{BrowserNews, Glimpse, Hand, Unpack},
        handling::{Handled, Handling},
        team::Team,
    },
    changes::DeletedBy,
    data::ChatCopy,
    notices::Thing,
    projects::{AddThings, NewProject, Project, ProjectChange, ProjectThing},
    screens::{Look, Touch},
    wiki::{Topic, WikiMemo},
};
use jiff::Timestamp;
use reqwest::Method;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use uuid::Uuid;

use crate::{Error, Session, calendar::here, hub::read, time_zone};

/// Talks to the hub's AI, see [`Session::ai`].
#[derive(Clone)]
pub struct Ai(Session);

impl Session {
    /// The AI that works for this user.
    pub fn ai(&self) -> Ai {
        Ai(self.clone())
    }
}

impl Ai {
    /// Which model does what for the person who asks.
    pub async fn uses(&self) -> Result<AiUses, Error> {
        self.get("/uses").await
    }

    pub async fn choose_for_use(&self, choice: &ChooseForUse) -> Result<AiUses, Error> {
        self.with(Method::PUT, "/uses", choice).await
    }

    /// The same for everyone who has not chosen another one, and for what people share. Only for administrators.
    pub async fn choose_for_home(&self, choice: &ChooseForUse) -> Result<AiUses, Error> {
        self.with(Method::PUT, "/uses/home", choice).await
    }

    /// Which models the AI uses in a chat between people. Only for those who are in it, as long as the AI is.
    pub async fn in_chat(&self, chat: Uuid) -> Result<AiInChat, Error> {
        self.0.get(&format!("/chats/{chat}/ai/model")).await
    }

    /// Chooses the model for a chat between people. The one that the home uses there when there is no name.
    pub async fn choose_model_in_chat(&self, chat: Uuid, model: Option<String>) -> Result<AiInChat, Error> {
        self.0.put(&format!("/chats/{chat}/ai/model"), &ChooseModel { model }).await
    }

    pub async fn choose_effort_in_chat(&self, chat: Uuid, effort: Option<AiEffort>) -> Result<AiInChat, Error> {
        self.0.put(&format!("/chats/{chat}/ai/effort"), &ChooseEffort { effort }).await
    }

    /// What the AI may look at by itself.
    pub async fn may_see(&self) -> Result<Vec<AiMaySee>, Error> {
        self.get("/sees").await
    }

    pub async fn let_see(&self, choice: LetAiSee) -> Result<Vec<AiMaySee>, Error> {
        self.with(Method::PUT, "/sees", &choice).await
    }

    /// Chooses the model for everything the AI does for this person. The default one when there is no name.
    pub async fn choose_model(&self, model: Option<String>) -> Result<(), Error> {
        self.with(Method::PUT, "/model", &ChooseModel { model }).await
    }

    /// Chooses how hard the AI thinks about what this person says. The usual effort of each model when there is none.
    pub async fn choose_effort(&self, effort: Option<AiEffort>) -> Result<(), Error> {
        self.with(Method::PUT, "/effort", &ChooseEffort { effort }).await
    }

    pub async fn status(&self) -> Result<AiStatus, Error> {
        self.get("/status").await
    }

    /// The owner's choice of models. Keys are never sent back.
    pub async fn settings(&self) -> Result<AiSettings, Error> {
        self.get("/settings").await
    }

    pub async fn change_settings(&self, settings: &AiSettings) -> Result<AiSettings, Error> {
        self.with(Method::PUT, "/settings", settings).await
    }

    /// What the AI has cost this month. Only for administrators.
    pub async fn spending(&self) -> Result<AiSpending, Error> {
        self.get("/spending").await
    }

    /// What a provider offers. An error means that the address or the key is wrong.
    pub async fn models(&self, provider: &AiProvider) -> Result<Vec<AiOffer>, Error> {
        self.post("/models", provider).await
    }

    /// The models that this person brought for themselves, with only the fields that go for one person.
    pub async fn own_settings(&self) -> Result<AiSettings, Error> {
        self.get("/own/settings").await
    }

    /// The hub adds to the name of a model if the home has one that is called the same.
    pub async fn change_own_settings(&self, settings: &AiSettings) -> Result<AiSettings, Error> {
        self.with(Method::PUT, "/own/settings", settings).await
    }

    /// Like [`Self::models`], for a provider that is only for this person.
    pub async fn own_models(&self, provider: &AiProvider) -> Result<Vec<AiOffer>, Error> {
        self.post("/own/models", provider).await
    }

    pub async fn own_troubles(&self) -> Result<Vec<AiTrouble>, Error> {
        self.get("/own/troubles").await
    }

    /// What this person has cost the home and themselves this month.
    pub async fn my_spending(&self) -> Result<MyAiSpending, Error> {
        self.get("/own/spending").await
    }

    /// What is wrong with the models right now. Only for administrators.
    pub async fn troubles(&self) -> Result<Vec<AiTrouble>, Error> {
        self.get("/troubles").await
    }

    /// Asks every model again, for when somebody has done something about it.
    pub async fn forget_troubles(&self) -> Result<(), Error> {
        self.with(Method::DELETE, "/troubles", &()).await
    }

    /// Programs on the hub's own computer that run a model.
    pub async fn at_home(&self) -> Result<Vec<AiProvider>, Error> {
        self.get("/at-home").await
    }

    /// Everything that happens from now on, for as long as the stream is read. It connects again by itself and then
    /// says [`AiEvent::Reload`]. It ends when this device is signed out.
    pub fn events(&self) -> impl Stream<Item = AiEvent> + Send + use<> {
        self.0.events("/ai/events")
    }

    /// Newest first, with tasks and helpers.
    pub async fn conversations(&self) -> Result<Vec<Conversation>, Error> {
        self.get("/conversations").await
    }

    /// All that somebody may want to keep, the oldest first, without helpers.
    pub async fn all_conversations(&self) -> Result<Vec<Conversation>, Error> {
        self.get("/conversations/all").await
    }

    /// Everything in a chat, for another hub.
    pub async fn copy_conversation(&self, id: Uuid) -> Result<ChatCopy, Error> {
        self.get(&format!("/conversations/{id}/copy")).await
    }

    /// Whether the chat was new here.
    pub async fn bring_conversation(&self, copy: &ChatCopy) -> Result<bool, Error> {
        self.post("/conversations/bring", copy).await
    }

    pub async fn conversation(&self, id: Uuid) -> Result<ConversationDetails, Error> {
        self.get(&format!("/conversations/{id}")).await
    }

    /// What a model got to read in this time, the newest first.
    pub async fn model_requests(
        &self,
        conversation: Uuid,
        since: Timestamp,
        until: Option<Timestamp>,
    ) -> Result<Vec<ModelRequest>, Error> {
        let until = until.map(|until| format!("&until={until}")).unwrap_or_default();
        self.get(&format!("/conversations/{conversation}/requests?since={since}{until}")).await
    }

    /// Exactly what a model got to read for one answer.
    pub async fn model_request(&self, conversation: Uuid, answer: Uuid) -> Result<ModelRequest, Error> {
        self.get(&format!("/conversations/{conversation}/answers/{answer}/request")).await
    }

    /// The page that the assistant has open for this conversation, live. It ends when its browser is closed, and is not
    /// found as long as there is none.
    pub async fn browser(&self, conversation: Uuid) -> Result<impl Stream<Item = Glimpse> + Send + use<>, Error> {
        let path = format!("/ai/conversations/{conversation}/browser");
        // A copy for later would wait for the end.
        let bytes = self.0.send_large(Method::GET, &path, |request| request).await?.bytes_stream();
        let begin = Some((Box::pin(bytes), Unpack::default()));
        Ok(futures::stream::unfold(begin, |rest| async move {
            let (mut bytes, mut unpack) = rest?;
            loop {
                match unpack.take() {
                    Some(gone @ Glimpse::News(BrowserNews::Gone)) => return Some((gone, None)),
                    Some(glimpse) => return Some((glimpse, Some((bytes, unpack)))),
                    None => unpack.push(&bytes.next().await?.ok()?),
                }
            }
        }))
    }

    /// Something large that a step in a conversation put aside, see
    /// [`Kept`](hub_protocol::ai::record::Kept).
    pub async fn kept(&self, conversation: Uuid, kept: Uuid) -> Result<Vec<u8>, Error> {
        self.bytes(&format!("/ai/conversations/{conversation}/kept/{kept}")).await
    }

    /// The same for a chat between people, with the same limits as for [`Ai::chat_step`].
    pub async fn chat_kept(&self, chat: Uuid, kept: Uuid) -> Result<Vec<u8>, Error> {
        self.bytes(&format!("/chats/{chat}/ai/kept/{kept}")).await
    }

    /// Shows a piece of an answer, after doing something with it if there is something to do. It is known by the call
    /// that made it.
    pub async fn piece(&self, conversation: Uuid, call: &str, touch: &Touch) -> Result<Look, Error> {
        let touch = Touch { time_zone: Some(time_zone()), ..touch.clone() };
        self.post(&format!("/conversations/{conversation}/pieces/{call}"), &touch).await
    }

    /// What went into a step of an answer in a chat between people, and what came out. Only for chats in this home, and
    /// not found once somebody has joined who was not there for it.
    pub async fn chat_step(&self, chat: Uuid, call: &str) -> Result<ChatStep, Error> {
        self.0.get(&format!("/chats/{chat}/ai/steps/{call}")).await
    }

    /// Like [`Ai::model_request`], for an answer in a chat between people. The same limits as for [`Ai::chat_step`].
    pub async fn chat_model_request(&self, chat: Uuid, answer: Uuid) -> Result<ModelRequest, Error> {
        self.0.get(&format!("/chats/{chat}/ai/answers/{answer}/request")).await
    }

    /// Like [`Ai::piece`], for an answer in a chat between people. The same limits as for [`Ai::chat_step`].
    pub async fn chat_piece(&self, chat: Uuid, call: &str, touch: &Touch) -> Result<Look, Error> {
        let touch = Touch { time_zone: Some(time_zone()), ..touch.clone() };
        self.0.post(&format!("/chats/{chat}/ai/pieces/{call}"), &touch).await
    }

    pub async fn start(&self, new: &NewConversation) -> Result<Conversation, Error> {
        self.post("/conversations", new).await
    }

    pub async fn change(&self, id: Uuid, change: &ConversationChange) -> Result<Conversation, Error> {
        self.with(Method::PATCH, &format!("/conversations/{id}"), change).await
    }

    /// What the wiki keeps from what somebody said there.
    pub async fn memories(&self, id: Uuid) -> Result<Vec<WikiMemo>, Error> {
        self.get(&format!("/conversations/{id}/memories")).await
    }

    /// `with_memories` also deletes what the wiki keeps from it. Undoing the change that comes back restores all of it.
    pub async fn delete(&self, id: Uuid, with_memories: bool) -> Result<DeletedBy, Error> {
        self.with(Method::DELETE, &format!("/conversations/{id}?with_memories={with_memories}"), &()).await
    }

    /// Writes to the AI. It interrupts what the AI is saying, unless the message says that it can wait.
    pub async fn send(&self, conversation: Uuid, message: &NewMessage) -> Result<Queued, Error> {
        self.post(&format!("/conversations/{conversation}/messages"), message).await
    }

    pub async fn say(&self, conversation: Uuid, text: &str) -> Result<Queued, Error> {
        let content = vec![Content::Text { text: text.into() }];
        let time_zone = Some(time_zone());
        self.send(conversation, &NewMessage { content, time_zone, ..Default::default() }).await
    }

    /// Lets a model that runs at home read what it needs for the next answer while someone is still writing.
    pub async fn get_ready(&self, about: AboutToWrite) -> Result<(), Error> {
        self.with(Method::PUT, "/ready", &about).await
    }

    /// Begins a new conversation with a message.
    pub async fn begin(&self, conversation: NewConversation, message: NewMessage) -> Result<Begun, Error> {
        self.post("/messages", &FirstWords { conversation, message }).await
    }

    /// Those of the family and those that only this person has, the newest first.
    pub async fn projects(&self) -> Result<Vec<Project>, Error> {
        self.get("/projects").await
    }

    pub async fn make_project(&self, new: &NewProject) -> Result<Project, Error> {
        self.post("/projects", new).await
    }

    pub async fn change_project(&self, id: Uuid, change: &ProjectChange) -> Result<Project, Error> {
        self.with(Method::PATCH, &format!("/projects/{id}"), change).await
    }

    /// Its conversations stay, and so does everything that belonged to it.
    /// Undoing the change that comes back restores it.
    pub async fn remove_project(&self, id: Uuid) -> Result<DeletedBy, Error> {
        self.with(Method::DELETE, &format!("/projects/{id}"), &()).await
    }

    pub async fn project_things(&self, project: Uuid) -> Result<Vec<ProjectThing>, Error> {
        self.get(&format!("/projects/{project}/things")).await
    }

    /// Returns everything that belongs to it now.
    pub async fn add_to_project(&self, project: Uuid, things: Vec<Uuid>) -> Result<Vec<ProjectThing>, Error> {
        self.post(&format!("/projects/{project}/things"), &AddThings { things }).await
    }

    /// Has a document read to the end, and what matters put into the wiki of those who can see it.
    pub async fn read_for_the_wiki(&self, file: Uuid) -> Result<(), Error> {
        self.post(&format!("/documents/{file}"), &()).await
    }

    /// The thing itself stays.
    pub async fn take_out_of_project(&self, project: Uuid, thing: Uuid) -> Result<(), Error> {
        self.with(Method::DELETE, &format!("/projects/{project}/things/{thing}"), &()).await
    }

    /// Takes back a message the AI has not seen yet.
    pub async fn take_back(&self, queued: Uuid) -> Result<Queued, Error> {
        self.with(Method::DELETE, &format!("/queued/{queued}"), &()).await
    }

    /// Returns the messages the AI had not seen yet.
    pub async fn stop(&self, conversation: Uuid) -> Result<Vec<Queued>, Error> {
        self.post(&format!("/conversations/{conversation}/stop"), &()).await
    }

    /// The helpers of a conversation, the first one first.
    pub async fn helpers(&self, conversation: Uuid) -> Result<Vec<Helper>, Error> {
        self.get(&format!("/conversations/{conversation}/helpers")).await
    }

    /// Everybody who works on something together with this conversation, or with the one that it helps, and when each of
    /// them did what.
    pub async fn team(&self, conversation: Uuid) -> Result<Team, Error> {
        self.get(&format!("/conversations/{conversation}/team")).await
    }

    /// The same for everything that goes on right now, or did within the last hour. What goes on comes first.
    pub async fn at_work(&self) -> Result<Vec<Team>, Error> {
        self.get("/at-work").await
    }

    /// Lets the AI go on after a problem or after it was stopped.
    pub async fn go_on(&self, conversation: Uuid) -> Result<(), Error> {
        self.post(&format!("/conversations/{conversation}/continue"), &()).await
    }

    pub async fn answer(&self, call: Uuid, answer: &Answer) -> Result<(), Error> {
        self.post(&format!("/calls/{call}/answer"), answer).await
    }

    /// What a change that waits for an answer would do by now. `clock_24` says how whoever looks writes times.
    pub async fn preview(&self, call: Uuid, clock_24: bool) -> Result<Preview, Error> {
        self.get(&format!("{}&clock_24={clock_24}", here(&format!("/calls/{call}/preview")))).await
    }

    pub async fn schedules(&self) -> Result<Vec<Schedule>, Error> {
        self.get("/schedules").await
    }

    /// Tells the AI what to keep doing. It sets up the task by itself.
    pub async fn add_task(&self, task: &NewTask) -> Result<Schedule, Error> {
        self.post("/schedules", task).await
    }

    /// Whether this task from another hub was new here. It is paused at first.
    pub async fn bring_schedule(&self, task: &Schedule) -> Result<bool, Error> {
        self.post("/schedules/bring", task).await
    }

    /// Undoes what a task did in this conversation.
    pub async fn undo_run(&self, conversation: Uuid) -> Result<Undone, Error> {
        self.post(&format!("/conversations/{conversation}/undo"), &()).await
    }

    pub async fn change_schedule(&self, id: Uuid, change: &ScheduleChange) -> Result<Schedule, Error> {
        self.with(Method::PATCH, &format!("/schedules/{id}"), change).await
    }

    pub async fn remove_schedule(&self, id: Uuid) -> Result<DeletedBy, Error> {
        self.with(Method::DELETE, &format!("/schedules/{id}"), &()).await
    }

    /// How the AI handles what comes in at one place, such as a mailbox, and what it did there lately.
    pub async fn handling(&self, topic: &Topic) -> Result<Handling, Error> {
        let session = &self.0;
        let topic = [("topic", topic.to_string())];
        read(session.send(Method::GET, "/ai/handling", |request| request.query(&topic)).await?).await
    }

    /// What the AI did about one thing that came in, such as a conversation by mail.
    pub async fn handled(&self, thing: &Thing) -> Result<Vec<Handled>, Error> {
        let kind = serde_json::to_value(thing.kind).unwrap_or_default();
        self.get(&format!("/handled/{}/{}", kind.as_str().unwrap_or_default(), thing.id)).await
    }

    /// What the AI noticed by itself, and how much of that this person wants.
    pub async fn ideas(&self) -> Result<Ideas, Error> {
        self.get("/ideas").await
    }

    /// How much the AI does without being asked in this person's own things.
    pub async fn choose_autonomy(&self, settings: &AutonomySettings) -> Result<(), Error> {
        self.with(Method::PUT, "/autonomy", settings).await
    }

    /// The same in one place, such as a mailbox. With no level it is as in everything.
    pub async fn choose_level(&self, topic: Topic, level: Option<Autonomy>) -> Result<(), Error> {
        self.with(Method::PUT, "/autonomy/area", &ChooseLevel { topic, level }).await
    }

    /// What the owner decides about that for everyone.
    pub async fn choose_household_autonomy(&self, household: &HouseholdAutonomy) -> Result<(), Error> {
        self.with(Method::PUT, "/autonomy/household", household).await
    }

    pub async fn answer_idea(&self, id: Uuid, answer: &Answer) -> Result<(), Error> {
        self.post(&format!("/ideas/{id}/answer"), answer).await
    }

    /// Undoes everything that the AI did for this idea.
    pub async fn undo_idea(&self, id: Uuid) -> Result<Undone, Error> {
        self.post(&format!("/ideas/{id}/undo"), &()).await
    }

    /// Lets the AI look now whether there is something to do. It takes as long as a small model needs.
    pub async fn look_around(&self) -> Result<LookedAround, Error> {
        self.post("/ideas/look", &()).await
    }

    /// Newest first.
    pub async fn notifications(&self) -> Result<Vec<Notification>, Error> {
        self.get("/notifications").await
    }

    pub async fn read_notifications(&self, ids: &[Uuid]) -> Result<(), Error> {
        self.post("/notifications/read", &json!({ "ids": ids })).await
    }

    /// Says which conversations somebody has in front of them here. The hub forgets it when the connection of
    /// [`events`](Self::events) ends.
    pub async fn looks_at(&self, conversations: &[Uuid]) -> Result<(), Error> {
        let (first, also) = conversations.split_at(conversations.len().min(1));
        self.with(Method::PUT, "/in-view", &InView { conversation: first.first().copied(), also: also.to_vec() }).await
    }

    /// Lets the AI put the wikis in order now, the one of this person and the one of the family, instead of waiting until it
    /// does that by itself.
    pub async fn tidy(&self) -> Result<(), Error> {
        self.post("/tidy", &()).await
    }

    /// What this person allowed the AI for good.
    pub async fn permissions(&self) -> Result<Vec<Permission>, Error> {
        self.get("/permissions").await
    }

    pub async fn take_permission(&self, key: &str) -> Result<(), Error> {
        self.post("/permissions/remove", &json!({ "key": key })).await
    }

    /// The websites that this person has signed in to for the AI.
    pub async fn websites(&self) -> Result<Vec<Website>, Error> {
        self.get("/websites").await
    }

    /// Opens a page to sign in on, for a call that waits for it if there is one. It is used like the page of a
    /// conversation, under the id of the website. `has_passkeys` is whether this device can ask them for theirs.
    pub async fn begin_sign_in(&self, address: &str, call: Option<Uuid>, has_passkeys: bool) -> Result<Website, Error> {
        self.post("/websites", &BeginSignIn { address: address.into(), call, by_hand: false, has_passkeys }).await
    }

    /// The same for somebody who wants to look at the website, or to do it all themselves.
    pub async fn open_website(&self, address: &str, has_passkeys: bool) -> Result<Website, Error> {
        self.post("/websites", &BeginSignIn { address: address.into(), call: None, by_hand: true, has_passkeys }).await
    }

    /// The person is done, so the AI can use the website as them from now on.
    pub async fn end_sign_in(&self, website: Uuid) -> Result<Website, Error> {
        self.post(&format!("/websites/{website}/done"), &()).await
    }

    /// Closes the page. Everything stays as it was before.
    pub async fn cancel_sign_in(&self, website: Uuid) -> Result<(), Error> {
        self.post(&format!("/websites/{website}/cancel"), &()).await
    }

    /// What the AI may do there, and which one reads it.
    pub async fn change_website(&self, website: Uuid, change: &ChangeWebsite) -> Result<Website, Error> {
        self.with(Method::PATCH, &format!("/websites/{website}"), change).await
    }

    /// Signs out of a website and removes everything that is left of it on the hub.
    pub async fn forget_website(&self, website: Uuid) -> Result<(), Error> {
        self.with(Method::DELETE, &format!("/websites/{website}"), &()).await
    }

    /// Uses the page that is open in a conversation, or to sign in, in this order. Wait for it before sending more.
    pub async fn use_page(&self, conversation: Uuid, hands: &[Hand]) -> Result<(), Error> {
        self.post(&format!("/conversations/{conversation}/browser"), &hands).await
    }

    /// Earlier versions of this person's private data.
    pub async fn restore_points(&self) -> Result<Vec<RestorePoint>, Error> {
        self.get("/restore-points").await
    }

    pub async fn go_back_to(&self, restore_point: Uuid) -> Result<RestorePoint, Error> {
        self.post(&format!("/restore-points/{restore_point}/restore"), &()).await
    }

    pub(crate) async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        self.0.get(&format!("/ai{path}")).await
    }

    async fn bytes(&self, path: &str) -> Result<Vec<u8>, Error> {
        let response = self.0.send(Method::GET, path, |request| request).await?;
        Ok(response.bytes().await?.to_vec())
    }

    pub(crate) async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        self.0.post(&format!("/ai{path}"), body).await
    }

    pub(crate) async fn with<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, Error> {
        read(self.0.send(method, &format!("/ai{path}"), |request| request.json(body)).await?).await
    }
}
