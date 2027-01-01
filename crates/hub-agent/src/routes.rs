use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::{
    Json, Router, body,
    extract::{DefaultBodyLimit, FromRef, FromRequestParts, Path, Query, State, rejection::JsonRejection},
    http::{header::CONTENT_TYPE, request::Parts},
    response::{
        IntoResponse, Response,
        sse::{Event as Sse, KeepAlive, KeepAliveStream, Sse as Stream},
    },
    routing::{any, delete, get, patch, post, put},
};
use futures::{StreamExt, stream::BoxStream};
use hub_browser::{Held, Press, Size, View};
use hub_files::FilesError;
use hub_home::Asking;
use hub_live::To;
use hub_notice::Here;
use hub_protocol::{
    Audience, Kept, ProblemCode, RestorePoint,
    access::{AboutToShare, AfterDoubt, Checked},
    activity::ModelRequest,
    ai::{
        AboutToWrite, AiEvent, AiMaySee, AiOffer, AiPrice, AiProtocol, AiProvider, AiSees, AiSettings, AiSpending,
        AiStatus, AiTrouble, AiUse, AiUses, Answer, Autonomy, AutonomySettings, BeginSignIn, Begun, ChangeWebsite,
        ChooseEffort, ChooseForUse, ChooseLevel, ChooseModel, Computer, Content, Conversation, ConversationChange,
        ConversationDetails, ConversationKind, Effects, FirstWords, Helper, HouseholdAutonomy, Ideas, InView, LetAiSee,
        LookedAround, MODELS, MyAiSpending, NewConversation, NewMessage, NewTask, Notification, Permission, Preview,
        Queued, Schedule, ScheduleChange, Undone, Viewers, WaitsFor, Website,
        browser::Hand,
        computer::{ComputerNews, RunningCommand},
        computers::{
            Ask, ComputerCall, ComputerReady, ComputerResult, KeepFile, KnownComputer, OpenComputer, THE_HUB, Told,
        },
        handling::{Handled, Handling},
        team::Team,
    },
    changes::DeletedBy,
    data::{ChatCopy, DATA_FORMAT},
    projects::{AddThings, NewProject, Project, ProjectChange, ProjectThing},
    screens::{self, ShowProgram},
    wiki::{Topic, WikiMemo},
};
use hub_web::{Administrator, ApiError, Gate, SignedIn};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Stored;
use tokio_stream::wrappers::UnboundedReceiverStream;
use uuid::Uuid;

use crate::{
    Agents, Shared,
    account::{self, Account, Listener, WorksFor},
    answer,
    books::{Body, Books, CallState, Letter, NewLetter, Origin, StoredCall, Talk, text_of, word},
    computers::NotDone,
    context,
    documents::AddError,
    doubts,
    finds::CONVERSATIONS,
    handling, helpers, ideas, mcp, moving,
    own::Own,
    programs,
    projects::ProjectError,
    ready,
    secrecy::Secrecy,
    settings::{self, Wishes},
    show, tasks, team, tidy, timer, tools, watching,
    websites::{self as pages, WebsiteError},
};

type Reply<T> = Result<Json<T>, ApiError>;
type Sent<T> = Result<Json<T>, JsonRejection>;

/// Photos in messages make requests large.
const LARGEST_MESSAGE: usize = 24 * 1024 * 1024;

/// A chat from another hub comes with all the pictures in it.
const LARGEST_CHAT: usize = 512 * 1024 * 1024;

/// With libraries, it is still the program alone that is sent.
const LARGEST_PROGRAM: usize = 4 * 1024 * 1024;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    agents: Agents,
}

/// Everything under `/v1/ai`.
pub fn router(gate: Gate, agents: Agents) -> Router {
    let routes = Router::new()
        .route("/status", get(status))
        .route("/spending", get(spending))
        .route("/settings", get(settings).put(change_settings))
        .route("/models", post(models))
        .route("/troubles", get(troubles).delete(forget_troubles))
        .route("/at-home", get(at_home))
        .route("/own/settings", get(own_settings).put(change_own_settings))
        .route("/own/models", post(own_models))
        .route("/own/troubles", get(own_troubles))
        .route("/own/spending", get(my_spending))
        .route("/events", get(events))
        .route("/conversations", get(conversations).post(start))
        .route("/conversations/{id}", get(conversation).patch(change).delete(remove))
        .route("/conversations/all", get(all_conversations))
        .route("/conversations/{id}/memories", get(memories))
        .route("/conversations/{id}/copy", get(copy_conversation))
        .route("/conversations/{id}/requests", get(model_requests))
        .route("/conversations/{id}/answers/{answer}/request", get(model_request))
        .route("/conversations/{id}/pieces/{call}", post(touch_piece))
        .route("/conversations/{id}/kept/{kept}", get(kept))
        .route("/programs/picture", post(picture_of_program).layer(DefaultBodyLimit::max(LARGEST_PROGRAM)))
        .route("/conversations/{id}/browser", get(browser).post(use_page))
        .route("/conversations/{id}/helpers", get(all_helpers))
        .route("/conversations/{id}/team", get(whole_team))
        .route("/at-work", get(at_work))
        .route("/conversations/{id}/stop", post(stop))
        .route("/conversations/{id}/continue", post(go_on))
        .route("/documents/{file}", post(read_for_the_wiki))
        .route("/projects", get(all_projects).post(make_project))
        .route("/projects/{id}", patch(change_project).delete(remove_project))
        .route("/projects/{id}/things", get(project_things).post(add_things))
        .route("/projects/{id}/things/{thing}", delete(take_thing_out))
        .route("/model", put(choose_model))
        .route("/effort", put(choose_effort))
        .route("/uses", get(uses).put(choose_for_use))
        .route("/uses/home", put(choose_for_home))
        .route("/sees", get(may_see).put(let_see))
        .route("/queued/{id}", delete(take_back))
        .route("/calls/{id}/answer", post(answer))
        .route("/calls/{id}/preview", get(preview))
        .route("/computers", get(computers))
        .route("/computer/events", get(computer_events))
        .route("/computer/ready", post(computer_ready))
        .route("/computer/commands", post(computer_command))
        .route("/computer/news/{conversation}", post(computer_news))
        .route("/computer/parcels/{id}", get(open_parcel).put(fill_parcel))
        .route("/computers/{id}/keep", post(keep_file))
        .route("/computers/{id}/open-to", put(open_computer))
        .route("/schedules", get(schedules).post(add_task))
        .route("/schedules/bring", post(bring_schedule))
        .route("/schedules/{id}", patch(change_schedule).delete(remove_schedule))
        .route("/conversations/{id}/undo", post(undo_run))
        .route("/handling", get(handling_of))
        .route("/handled/{kind}/{id}", get(handled))
        .route("/ideas", get(ideas))
        .route("/ideas/look", post(look_around))
        .route("/ideas/{id}/answer", post(answer_idea))
        .route("/ideas/{id}/undo", post(undo_idea))
        .route("/sharing/check", post(check_sharing))
        .route("/sharing/check/{id}", put(answer_doubt))
        .route("/autonomy", put(choose_autonomy))
        .route("/autonomy/area", put(choose_level))
        .route("/autonomy/household", put(choose_for_the_household))
        .route("/notifications", get(notifications))
        .route("/notifications/read", post(read_notifications))
        .route("/in-view", put(looks_at))
        .route("/ready", put(get_ready))
        .route("/tidy", post(tidy_now))
        .route("/permissions", get(permissions))
        .route("/permissions/remove", post(take_permission))
        .route("/websites", get(websites).post(begin_sign_in))
        .route("/websites/{id}", patch(change_website).delete(forget_website))
        .route("/websites/{id}/done", post(end_sign_in))
        .route("/websites/{id}/cancel", post(cancel_sign_in))
        .route("/restore-points", get(restore_points))
        .route("/restore-points/{id}/restore", post(restore))
        .layer(DefaultBodyLimit::max(256 * 1024));
    let messages = Router::new()
        .route("/conversations/{id}/messages", post(send))
        .route("/messages", post(begin_with))
        // Files on the computers can be pictures as well.
        .route("/computers/{id}/ask", post(ask_computer))
        .route("/computer/calls/{id}", post(computer_result))
        .route("/computer/asked/{id}", post(computer_told))
        .layer(DefaultBodyLimit::max(LARGEST_MESSAGE));
    let chats = Router::new()
        .route("/conversations/bring", post(bring_conversation))
        .layer(DefaultBodyLimit::max(LARGEST_CHAT));
    Router::new().nest("/ai", routes.merge(messages).merge(chats)).with_state(RouterState { gate, agents })
}

/// For AI apps from elsewhere.
pub fn outside_router(gate: Gate, agents: Agents) -> Router {
    Router::new().route(mcp::PATH, any(mcp::answer)).with_state(RouterState { gate, agents })
}

/// The books of the person asking. Every handler for something personal takes this, so none can reach anybody else's.
struct Mine {
    account: Arc<Account>,
    who: SignedIn,
    agents: Agents,
}

impl<S: Send + Sync> FromRequestParts<S> for Mine
where
    Agents: FromRef<S>,
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let who = SignedIn::from_request_parts(parts, state).await?;
        let agents = Agents::from_ref(state);
        let account = agents.account(who.user_id, who.person_id).await?;
        Ok(Self { account, who, agents })
    }
}

/// A computer at work. The account is that of whoever it works for on this line, which can be somebody whom its owner lets
/// use it. Then `who` is still the owner, and this is only for what a computer has to say.
struct AtWork(Mine);

/// For whom a computer works on a line, see [`ComputerEvent::OpenTo`](hub_protocol::ai::computers::ComputerEvent::OpenTo).
#[derive(Deserialize)]
struct WorksForWhom {
    #[serde(rename = "for")]
    person: Option<Uuid>,
}

impl<S: Send + Sync> FromRequestParts<S> for AtWork
where
    Agents: FromRef<S>,
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let mine = Mine::from_request_parts(parts, state).await?;
        let Query(WorksForWhom { person }) = Query::try_from_uri(&parts.uri).map_err(|_| ApiError::not_found())?;
        let Some(person) = person.filter(|person| *person != mine.who.person_id) else { return Ok(Self(mine)) };
        let user = mine.agents.user_of_computer(mine.who.user_id, mine.who.device_id, person).await;
        let account = user.map_err(ApiError::internal)?.ok_or_else(ApiError::not_found)?;
        Ok(Self(Mine { account, ..mine }))
    }
}

impl AtWork {
    fn is_lent(&self) -> bool {
        !matches!(self.0.account.works_for, WorksFor::Person { user, .. } if user == self.0.who.user_id)
    }
}

impl Mine {
    fn asking(&self) -> Asking {
        Asking { user: self.who.user_id, person: self.who.person_id }
    }

    async fn talk(&self, id: Uuid) -> Result<Talk, ApiError> {
        self.account.books.talk(id).await?.ok_or_else(ApiError::not_found)
    }

    /// Whose private things these are, and with which account.
    fn whose(&self) -> (Option<Uuid>, Option<(Uuid, Uuid)>) {
        (Some(self.who.user_id), Some((self.who.user_id, self.who.person_id)))
    }

    async fn choosing<T, E>(&self, choose: impl Future<Output = Result<T, E>>) -> Result<T, E> {
        self.agents.choosing(self.whose(), self.who.person_id, choose).await
    }
}

// The choice of models

async fn status(State(agents): State<Agents>, mine: Mine) -> Reply<AiStatus> {
    let settings = &agents.0.shared.settings;
    let models: Vec<_> = mine.account.models().into_iter().map(|one| one.choice).collect();
    let first = mine.account.line_for(AiUse::Assistant).await?.into_iter().next();
    Ok(Json(AiStatus {
        ready: !models.is_empty(),
        effort: first.as_ref().map(|one| settings::effort_of(&one.model)).unwrap_or_default(),
        model: first.map(|one| one.choice.name),
        models,
        standins: settings.standins(),
        sends_to: agents.sends_to(mine.who.user_id, mine.who.person_id).await?,
    }))
}

async fn choose_model(mine: Mine, choice: Sent<ChooseModel>) -> Reply<()> {
    let model = choice?.0.model.filter(|model| !model.is_empty());
    is_known(&mine.account, model.as_deref())?;
    mine.choosing(mine.account.books.set_model(model.as_deref())).await?;
    mine.account.models_changed(AiEvent::ModelChosen { model });
    Ok(Json(()))
}

async fn choose_effort(mine: Mine, choice: Sent<ChooseEffort>) -> Reply<()> {
    mine.account.books.set_effort(choice?.0.effort).await?;
    mine.account.show_models(AiEvent::EffortChosen);
    Ok(Json(()))
}

/// Which model does what for this person.
async fn uses(mine: Mine) -> Reply<AiUses> {
    let settings = &mine.account.hub.settings;
    let now = |wishes: &Wishes| AiUse::ALL.map(|what| settings.now(what, wishes)).into();
    let (own, home) = (now(&mine.account.wishes().await?), now(&Wishes::default()));
    let models = mine.account.models();
    let choices = settings.choices(&models, &mine.account.wishes().await?);
    let first = mine.account.line_for(AiUse::Assistant).await?.into_iter().next();
    Ok(Json(AiUses {
        own,
        home,
        hundred: settings::cost_of_a_hundred(&models),
        effort: first.map(|one| settings::effort_of(&one.model)).unwrap_or_default(),
        too_small_for: mine.account.hub.too_small_for(&models),
        models: choices,
        instead: mine.account.instead(),
    }))
}

async fn choose_for_use(mine: Mine, choice: Sent<ChooseForUse>) -> Reply<AiUses> {
    let ChooseForUse { what, model } = choice?.0;
    is_known(&mine.account, model.as_deref())?;
    mine.choosing(mine.account.books.set_model_for(what, model.as_deref())).await?;
    mine.account.models_changed(match what {
        AiUse::Assistant => AiEvent::ModelChosen { model },
        // Who gets to read something can be somebody else now.
        _ => AiEvent::Reload,
    });
    uses(mine).await
}

/// Which model does this for everybody who has not chosen another one, and where people share something.
async fn choose_for_home(Administrator(_): Administrator, mine: Mine, choice: Sent<ChooseForUse>) -> Reply<AiUses> {
    let ChooseForUse { what, model } = choice?.0;
    let agents = &mine.agents;
    let change = async { agents.0.shared.settings.choose(what, model).map_err(ApiError::bad_request) };
    settings_change(agents, mine.who.person_id, change).await?;
    uses(mine).await
}

/// What the AI may look at by itself, of everything that this person sees.
async fn may_see(mine: Mine) -> Reply<Vec<AiMaySee>> {
    let Mine { who, agents, .. } = &mine;
    let decides = who.role.is_in_charge();
    let mut all = agents.may_see(None, None).await;
    all.iter_mut().for_each(|one| (one.yours, one.asks) = (decides, decides && one.asks));
    for circle in agents.0.private_homes.circles().of(who.person_id) {
        // Nobody is asked about an empty group. There are many, because every chat is one.
        let has_photos = agents.0.shared.files.has_photos(circle.id).await.map_err(anyhow::Error::from)?;
        all.extend(agents.may_see(Some(circle.id), None).await.into_iter().map(|one| AiMaySee {
            asks: one.asks
                && match one.what {
                    AiSees::Photos => has_photos,
                    AiSees::Uploads | AiSees::Other => false,
                },
            ..one
        }));
    }
    let (whose, account) = mine.whose();
    all.extend(agents.may_see(whose, account).await);
    Ok(Json(all))
}

/// Each person decides about what only they see, everyone in a group about what is in it, and administrators about what
/// everybody at home sees.
async fn let_see(mine: Mine, choice: Sent<LetAiSee>) -> Reply<Vec<AiMaySee>> {
    let LetAiSee { what, space, allowed } = choice?.0;
    let Mine { who, agents, .. } = &mine;
    let (whose, account) = match space {
        Audience::Private => mine.whose(),
        Audience::Home if who.role.is_in_charge() => (None, None),
        Audience::Home => {
            return Err(ApiError::new(
                ProblemCode::NotAllowed,
                "Only an administrator can change this for shared content",
            ));
        }
        Audience::Circle(id) => {
            let circle = agents.0.private_homes.circles().for_person(id, who.person_id);
            (Some(circle.ok_or_else(ApiError::not_found)?.id), None)
        }
    };
    let now = agents.may_see(whose, account).await.into_iter().find(|one| one.what == what);
    let now = now.ok_or_else(|| ApiError::bad_request("There is nothing like that for the AI to look at"))?;
    let consents = &agents.0.shared.consents;
    consents.set((what, whose), allowed, now.model.as_ref(), who.person_id).map_err(anyhow::Error::from)?;
    agents.0.shared.files.judge_changed();
    // Some may have waited for that.
    mine.account.something_arrived.notify_one();
    may_see(mine).await
}

fn is_known(account: &Account, model: Option<&str>) -> Result<(), ApiError> {
    match model {
        Some(name) if !account.models().iter().any(|one| one.choice.name == name) => {
            Err(ApiError::bad_request("There is no such model"))
        }
        _ => Ok(()),
    }
}

async fn settings(State(agents): State<Agents>, _: Administrator) -> Json<AiSettings> {
    Json(agents.0.shared.settings.shown())
}

async fn spending(State(agents): State<Agents>, _: Administrator) -> Json<AiSpending> {
    Json(agents.0.shared.spending.this_month())
}

/// What is wrong with the models right now.
async fn troubles(State(agents): State<Agents>, _: Administrator) -> Json<Vec<AiTrouble>> {
    Json(agents.0.shared.standins.troubles(None))
}

// The models that somebody brings for themselves

impl Mine {
    fn own(&self) -> Result<&Own, ApiError> {
        self.account.own.as_deref().ok_or_else(ApiError::not_found)
    }
}

async fn own_settings(mine: Mine) -> Reply<AiSettings> {
    Ok(Json(mine.own()?.settings.shown()))
}

async fn change_own_settings(mine: Mine, new: Sent<AiSettings>) -> Reply<AiSettings> {
    let own = mine.own()?;
    let shared = &mine.account.hub;
    let home = shared.settings.get();
    let of_the_home = home.models.iter().map(|model| &model.name).chain(&home.were_at_home).cloned().collect();
    own.change(new?.0, &of_the_home).map_err(ApiError::bad_request)?;
    own.sign_out_of_the_rest().await;
    shared.standins.forget(Some(own.person()));
    mine.account.go_on().await?;
    mine.account.models_changed(AiEvent::Reload);
    Ok(Json(own.settings.shown()))
}

async fn own_models(mine: Mine, provider: Sent<AiProvider>) -> Reply<Vec<AiOffer>> {
    let own = mine.own()?;
    let provider = own.settings.with_known_key(provider?.0);
    own.check(&provider).map_err(ApiError::bad_request)?;
    let endpoint = own.endpoint(&provider).await.map_err(|error| ApiError::bad_request(error.to_string()))?;
    offers(&mine.account.hub, &endpoint).await
}

async fn own_troubles(mine: Mine) -> Reply<Vec<AiTrouble>> {
    Ok(Json(mine.account.hub.standins.troubles(Some(mine.own()?.person()))))
}

/// What this person has cost the home and themselves.
async fn my_spending(mine: Mine) -> Reply<MyAiSpending> {
    let (own, shared) = (mine.own()?, &mine.account.hub);
    Ok(Json(MyAiSpending {
        home: shared.spending.of(own.person()),
        limit: shared.settings.limits(Some(own.person())).person,
        own: own.spending.this_month(),
    }))
}

/// The owner has done something about them, so everybody is asked again.
async fn forget_troubles(State(agents): State<Agents>, _: Administrator) -> Reply<()> {
    agents.go_on_everywhere().await?;
    Ok(Json(()))
}

async fn change_settings(
    State(agents): State<Agents>,
    Administrator(who): Administrator,
    new: Sent<AiSettings>,
) -> Reply<AiSettings> {
    let mut new = new?.0;
    // Nobody's subscription pays for the others.
    new.providers.iter_mut().for_each(|provider| provider.account = None);
    let change = async { agents.0.shared.settings.change(new).map_err(ApiError::bad_request) };
    settings_change(&agents, who.person_id, change).await?;
    Ok(Json(agents.0.shared.settings.shown()))
}

/// Changes something about the models of the home, and lets everything go on with that.
async fn settings_change(
    agents: &Agents,
    person: Uuid,
    change: impl Future<Output = Result<(), ApiError>>,
) -> Result<(), ApiError> {
    agents.choosing((None, None), person, change).await?;
    agents.start_keepers().await;
    agents.go_on_everywhere().await?;
    for account in agents.opened() {
        // Open apps may have a choice more now, or one less.
        account.emit(AiEvent::Reload);
    }
    agents.0.shared.files.judge_changed();
    agents.0.shared.live.tell(To::Everyone, MODELS);
    Ok(())
}

/// Asks a provider what it offers. This also shows whether the address and the key are right.
async fn models(State(agents): State<Agents>, _: Administrator, provider: Sent<AiProvider>) -> Reply<Vec<AiOffer>> {
    let shared = &agents.0.shared;
    offers(shared, &settings::endpoint(&shared.settings.with_known_key(provider?.0))).await
}

async fn offers(shared: &Shared, endpoint: &hub_ai::Endpoint) -> Reply<Vec<AiOffer>> {
    let models = shared.spending.client().models(endpoint).await;
    let models = models.map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok(Json(
        models
            .into_iter()
            .map(|model| AiOffer {
                model: model.name,
                title: model.title,
                context_window: model.context_window,
                max_output: model.max_output,
                price: model.price.map(|price| AiPrice {
                    input: price.input,
                    cached: price.cached,
                    output: price.output,
                }),
            })
            .collect(),
    ))
}

/// Programs that run models and where they listen, unless somebody changed it.
const AT_HOME: [(&str, u16); 4] = [("Ollama", 11434), ("LM Studio", 1234), ("llama.cpp", 8080), ("vLLM", 8000)];

/// Looks for programs on the hub's own computer that run a model.
async fn at_home(State(agents): State<Agents>, _: Administrator) -> Json<Vec<AiProvider>> {
    let ask = AT_HOME.map(|(name, port)| {
        let provider = AiProvider {
            name: name.into(),
            protocol: AiProtocol::OpenAiChat,
            address: Some(format!("http://127.0.0.1:{port}/v1")),
            key: None,
            has_key: false,
            account: None,
            passes_on: false,
        };
        let ai = agents.0.shared.spending.client();
        async move {
            let endpoint = settings::endpoint(&provider);
            let models = tokio::time::timeout(Duration::from_secs(2), ai.models(&endpoint)).await;
            // Something else may listen there, which offers no models.
            matches!(models, Ok(Ok(models)) if !models.is_empty()).then_some(provider)
        }
    });
    Json(futures::future::join_all(ask).await.into_iter().flatten().collect())
}

// Events

type Events = Stream<KeepAliveStream<BoxStream<'static, Result<Sse, Infallible>>>>;

async fn events(State(gate): State<Gate>, mine: Mine) -> Events {
    let listener = Listener::new(mine.account.clone(), mine.who.device_id);
    let news = tokio_stream::wrappers::BroadcastStream::new(mine.account.listen());
    let news = news.map(move |event| {
        let _listens = &listener;
        // One that was too slow has missed something.
        event.unwrap_or(AiEvent::Reload)
    });
    tell_all(&gate, &mine, futures::stream::iter([AiEvent::Reload]).chain(news))
}

/// Until the hub stops, or the one who listens is signed out.
fn tell_all<T: Serialize>(gate: &Gate, mine: &Mine, events: impl futures::Stream<Item = T> + Send + 'static) -> Events {
    let mut closing = mine.agents.0.closing.subscribe();
    let signed_out = gate.signed_out(&mine.who);
    let over = async move {
        tokio::select! {
            _ = closing.recv() => {}
            () = signed_out => {}
        }
    };
    let events = events.map(|event| Ok(Sse::default().json_data(event).unwrap_or_default()));
    Stream::new(events.take_until(Box::pin(over)).boxed())
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
}

// Conversations

async fn conversations(mine: Mine) -> Reply<Vec<Conversation>> {
    Ok(Json(mine.account.books.talks().await?.into_iter().map(|talk| talk.shown).collect()))
}

/// For whoever wants to have a copy of them.
async fn all_conversations(mine: Mine) -> Reply<Vec<Conversation>> {
    Ok(Json(mine.account.books.all_talks().await?.into_iter().map(|talk| talk.shown).collect()))
}

async fn copy_conversation(mine: Mine, Path(id): Path<Uuid>) -> Reply<ChatCopy> {
    Ok(Json(moving::take(&mine.account.books, id).await?.ok_or_else(ApiError::not_found)?))
}

/// A chat from another hub. Says whether it is new here.
async fn bring_conversation(mine: Mine, copy: Sent<ChatCopy>) -> Reply<bool> {
    let copy = copy?.0;
    if copy.format > DATA_FORMAT {
        return Err(ApiError::bad_request("This export is from a newer version. Update this hub and try again"));
    }
    let account = &mine.account;
    let project = match copy.project {
        Some(id) => account.project(id).await.ok().map(|project| project.id),
        None => None,
    };
    let is_new = moving::bring(&account.books, &copy, project).await.map_err(|error| {
        tracing::warn!("A chat from another hub cannot be read: {error:#}");
        ApiError::bad_request("This chat is damaged or from a newer version")
    })?;
    if is_new {
        account.changed(CONVERSATIONS, copy.id);
        account.show(mine.talk(copy.id).await?.shown);
    }
    Ok(Json(is_new))
}

async fn start(mine: Mine, new: Sent<NewConversation>) -> Reply<Conversation> {
    Ok(Json(begin(&mine, new?.0).await?))
}

async fn begin(mine: &Mine, new: NewConversation) -> Result<Conversation, ApiError> {
    let title = new.title.unwrap_or_default();
    let model = new.model.filter(|model| !model.is_empty());
    if let Some(project) = new.project {
        mine.account.project(project).await?;
    }
    let books = &mine.account.books;
    let talk = books.new_talk(ConversationKind::Chat, &title, model.as_deref(), new.project, &Secrecy::Open).await?;
    if !title.is_empty() {
        sqlx::query("update conversations set title_by_person = true where id = $1")
            .bind(talk.shown.id)
            .execute(&books.pool)
            .await?;
    }
    mine.account.show(talk.shown.clone());
    Ok(talk.shown)
}

/// Does not wait for the model, and neither does whoever writes.
async fn get_ready(mine: Mine, about: Sent<AboutToWrite>) -> Reply<()> {
    let AboutToWrite { conversation, project } = about?.0;
    if let Some(project) = project {
        mine.account.project(project).await?;
    }
    let talk = match conversation {
        Some(id) => mine.account.books.talk(id).await?.ok_or_else(ApiError::not_found)?,
        None => mine.account.books.next_talk(project).await?,
    };
    ready::begin(&mine.account, talk);
    Ok(Json(()))
}

async fn conversation(mine: Mine, Path(id): Path<Uuid>) -> Reply<ConversationDetails> {
    let account = &mine.account;
    let look = account.books.look_at(id).await?.ok_or_else(ApiError::not_found)?;
    let (done, open): (Vec<_>, Vec<_>) = look.calls.iter().partition(|call| call.state == CallState::Done);
    let result = |call: &StoredCall| show::result(&call.call.id, &call.output, call.failed, &call.extras);
    // Whatever was answered goes on in a moment, and cannot be answered twice.
    let waits_for = |call: &StoredCall| call.waits_for.clone().filter(|_| call.answer.is_none());
    // What a helper knows from the one that it helps stands there, and not in what it did itself.
    let known = look.talk.knows_until.and_then(|last| look.path.iter().position(|entry| entry.id == last));
    let own = &look.path[known.map_or(0, |last| last + 1)..];
    Ok(Json(ConversationDetails {
        entries: own.iter().filter_map(show::entry).collect(),
        calls: open
            .iter()
            .map(|call| show::call(&look.talk.shown, call, waits_for(call), account.running.record(call.id)))
            .collect(),
        results: done.into_iter().map(result).collect(),
        queued: account::queued(look.letters),
        draft: account.draft(id),
        commands: account.commands(id),
        conversation: look.talk.shown,
    }))
}

async fn all_helpers(mine: Mine, Path(id): Path<Uuid>) -> Reply<Vec<Helper>> {
    mine.talk(id).await?;
    Ok(Json(helpers::all(&mine.account, id).await?))
}

/// Who works on this together, and when each of them did what.
async fn whole_team(mine: Mine, Path(id): Path<Uuid>) -> Reply<Team> {
    let talk = mine.talk(id).await?;
    Ok(Json(team::of(&mine.account, &talk).await?.ok_or_else(ApiError::not_found)?))
}

/// The same for everything that goes on right now, or did a moment ago.
async fn at_work(mine: Mine) -> Reply<Vec<Team>> {
    Ok(Json(team::at_work(&mine.account).await?))
}

/// Something that is too large for the conversation itself, see [`Kept`](hub_protocol::ai::record::Kept).
async fn kept(mine: Mine, Path((id, kept)): Path<(Uuid, Uuid)>) -> Result<impl IntoResponse, ApiError> {
    let (media_type, content) = mine.account.books.kept(id, kept).await?.ok_or_else(ApiError::not_found)?;
    Ok(([(CONTENT_TYPE, media_type)], content))
}

/// The page that is open for this conversation, live for as long as somebody looks on.
async fn browser(mine: Mine, Path(id): Path<Uuid>) -> Result<impl IntoResponse, ApiError> {
    let view = page(&mine, id).await?;
    let glimpses = watching::watch(mine.account.hub.browsers.clone(), id, view);
    let content = axum::body::Body::from_stream(glimpses.map(Ok::<_, Infallible>));
    Ok(([(CONTENT_TYPE, "application/octet-stream")], content))
}

/// Exactly what a model got to read before it wrote this, and what it wrote.
async fn model_request(mine: Mine, Path((id, answer)): Path<(Uuid, Uuid)>) -> Reply<ModelRequest> {
    Ok(Json(answer::request(&mine.account, id, answer).await?.ok_or_else(ApiError::not_found)?))
}

#[derive(Deserialize)]
struct Period {
    since: Timestamp,
    #[serde(default)]
    until: Option<Timestamp>,
}

/// The same for all that it wrote in this time, the newest first.
async fn model_requests(mine: Mine, Path(id): Path<Uuid>, Query(period): Query<Period>) -> Reply<Vec<ModelRequest>> {
    mine.talk(id).await?;
    let until = period.until.unwrap_or(Timestamp::MAX);
    Ok(Json(answer::requests(&mine.account, id, period.since..=until).await?))
}

async fn change(mine: Mine, Path(id): Path<Uuid>, change: Sent<ConversationChange>) -> Reply<Conversation> {
    let change = change?.0;
    mine.talk(id).await?;
    if let Some(project) = change.project {
        mine.account.put_into_project(id, Some(project).filter(|project| !project.is_nil())).await?;
    }
    if let Some(computer) = change.computer {
        let computer = usable(&mine, computer).await?;
        mine.account.work_there(id, Some(&computer).filter(|computer| !computer.folder.is_empty())).await?;
    }
    if let Some(place) = change.also_on {
        let place = usable(&mine, place).await?;
        mine.account.also_work_there(&mine.talk(id).await?, &place).await?;
    }
    sqlx::query(
        "update conversations set title = coalesce($2, title), title_by_person = title_by_person or $2 is not null,
             model = case when $3 is null then model else nullif($3, '') end, archived = coalesce($4, archived),
             effort = case when $5 then $6 else effort end
         where id = $1",
    )
    .bind(id)
    .bind(change.title)
    .bind(change.model)
    .bind(change.archived)
    .bind(change.effort.is_some())
    .bind(change.effort.flatten().map(word))
    .execute(&mine.account.books.pool)
    .await?;
    mine.account.changed(CONVERSATIONS, id);
    let talk = mine.talk(id).await?;
    mine.account.note_title(&talk.shown).await;
    mine.account.show(talk.shown.clone());
    Ok(Json(talk.shown))
}

/// Runs a program for somebody whose device can't, and shows what it looks like.
async fn picture_of_program(mine: Mine, wanted: Sent<ShowProgram>) -> Result<Response, ApiError> {
    let eyes = match mine.account.works_for {
        WorksFor::Person { user, person } => {
            let files = &mine.account.hub.files;
            programs::eyes_of(files, files.viewer(user, person, false).await?)
        }
        _ => return Err(ApiError::not_found()),
    };
    let picture = mine.account.hub.programs.picture(&wanted?.0, &eyes).await.map_err(|error| {
        tracing::warn!(%error, "there is no picture of a program");
        ApiError::refused("The hub can't show this program")
    })?;
    Ok(([(CONTENT_TYPE, "image/png")], picture).into_response())
}

/// What the wiki keeps from what somebody said there.
async fn memories(mine: Mine, Path(id): Path<Uuid>) -> Reply<Vec<WikiMemo>> {
    mine.talk(id).await?;
    Ok(Json(mine.account.hub.wikis.memos_of_talk(mine.asking(), id).await?))
}

#[derive(Deserialize)]
struct Remove {
    /// Also what the wiki keeps from it.
    #[serde(default)]
    with_memories: bool,
}

async fn remove(mine: Mine, Path(id): Path<Uuid>, Query(remove): Query<Remove>) -> Reply<DeletedBy> {
    let talk = mine.talk(id).await?;
    if remove.with_memories {
        mine.account.hub.wikis.delete_talk(mine.asking(), id).await?;
    }
    let change = mine.account.delete_talk(&talk, mine.who.person_id).await?.ok_or_else(ApiError::not_found)?;
    Ok(Json(DeletedBy { change }))
}

async fn send(mine: Mine, Path(id): Path<Uuid>, message: Sent<NewMessage>) -> Reply<Queued> {
    Ok(Json(put_in(&mine, id, message?.0).await?))
}

async fn begin_with(mine: Mine, first: Sent<FirstWords>) -> Reply<Begun> {
    let FirstWords { conversation, message } = first?.0;
    require_words(&message)?;
    let id = begin(&mine, conversation).await?.id;
    let queued = put_in(&mine, id, message).await?;
    Ok(Json(Begun { conversation: mine.talk(id).await?.shown, queued }))
}

fn require_words(message: &NewMessage) -> Result<(), ApiError> {
    if message.replaces.is_some() && message.content.is_empty() {
        return Ok(());
    }
    let has_image = message.content.iter().any(|content| matches!(content, Content::Image { .. }));
    if text_of(&message.content).trim().is_empty() && !has_image {
        return Err(ApiError::bad_request("The message is empty"));
    }
    Ok(())
}

async fn put_in(mine: &Mine, id: Uuid, mut message: NewMessage) -> Result<Queued, ApiError> {
    let talk = mine.talk(id).await?;
    require_words(&message)?;
    if talk.shown.kind == ConversationKind::Idea {
        ideas::taken_over(&mine.account, id).await?;
    }
    let books = &mine.account.books;
    books.write_on(id, mine.who.device_id).await?;
    if let Some(zone) = message.time_zone.filter(|zone| jiff::tz::TimeZone::get(zone).is_ok()) {
        mine.account.set_time_zone(&zone).await?;
    }
    if let Some(replaced) = message.replaces {
        let path = books.path(talk.head).await?;
        let earlier = path.into_iter().find(|entry| entry.id == replaced).map(|entry| entry.body);
        let Some(Body::Person { content, pressed, .. }) = earlier else { return Err(ApiError::not_found()) };
        if message.content.is_empty() {
            (message.content, message.pressed) = (content, pressed);
        }
        books.ask_to_stop(id).await?;
    }
    let letter = NewLetter {
        origin: Origin::Person,
        notice: false,
        content: message.content,
        later: message.later,
        quiet: false,
        replaces: message.replaces,
        undo: message.undo,
        schedule: None,
        private: false,
        pressed: message.pressed,
        effects: Effects::default(),
        written_on: Some(mine.who.device_id),
        written_by: None,
    };
    let letter_id = Books::post(&mut *books.pool.acquire().await?, id, &letter).await?;
    mine.account.show_queue(id).await?;
    mine.account.nudge(id);
    Ok(Queued { id: letter_id, content: letter.content })
}

/// Takes back a message the AI has not seen yet.
async fn take_back(mine: Mine, Path(id): Path<Uuid>) -> Reply<Queued> {
    let taken: Option<(Uuid, Stored<Vec<Content>>)> =
        sqlx::query_as("delete from inbox where id = $1 and not notice returning conversation_id, content")
            .bind(id)
            .fetch_optional(&mine.account.books.pool)
            .await?;
    let (conversation, content) = taken.ok_or_else(ApiError::not_found)?;
    mine.account.show_queue(conversation).await?;
    Ok(Json(Queued { id, content: content.0 }))
}

/// Shows a piece of an answer as it is now, after doing something with it if there is something to do.
async fn touch_piece(
    mine: Mine,
    Path((id, call)): Path<(Uuid, String)>,
    touch: Sent<screens::Touch>,
) -> Reply<screens::Look> {
    let Json(touch) = touch.map_err(ApiError::from)?;
    let shown = mine.account.books.call_and_extras(id, tools::SHOW, &call).await?;
    let (input, extras) = shown.ok_or_else(ApiError::not_found)?;
    let look = tools::touch(&mine.account, (id, &call, &input), &extras.elements, touch, None).await?;
    Ok(Json(look.ok_or_else(ApiError::not_found)?))
}

/// Stops the work. Messages the AI has not seen yet come back, so that the app can offer them again.
async fn stop(mine: Mine, Path(id): Path<Uuid>) -> Reply<Vec<Queued>> {
    mine.talk(id).await?;
    let account = &mine.account;
    // In one step, so that a message is either here or in the conversation.
    let mut back: Vec<Letter> =
        sqlx::query_as("delete from inbox where conversation_id = $1 and not notice returning *")
            .bind(id)
            .fetch_all(&account.books.pool)
            .await?;
    back.sort_by_key(|letter| letter.id);
    account.books.ask_to_stop(id).await?;
    account.show_queue(id).await?;
    account.nudge(id);
    Ok(Json(account::queued(back)))
}

/// Goes on after a problem or after it was stopped.
async fn go_on(mine: Mine, Path(id): Path<Uuid>) -> Reply<()> {
    let talk = mine.talk(id).await?;
    let books = &mine.account.books;
    if books.run(id).await?.is_none() {
        let path = books.path(talk.head).await?;
        if matches!(context::last_said(&path), Some(Body::Ai { .. }) | None) || tools::is_end(&path) {
            let letter = NewLetter::notice(Origin::Person, "Continue".into(), false);
            Books::post(&mut *books.pool.acquire().await?, id, &letter).await?;
        } else if let Err(error) = books.start_run(id, Origin::Person).await {
            // Pressed on two devices at the same moment.
            tracing::debug!("Already going on: {error}");
        }
    }
    mine.account.nudge(id);
    Ok(Json(()))
}

// Calls

async fn answer(mine: Mine, Path(id): Path<Uuid>, answer: Sent<Answer>) -> Reply<()> {
    let answer = answer?.0;
    let call = mine.account.books.call(id).await?.ok_or_else(ApiError::not_found)?;
    if !matches!(answer, Answer::Deny { .. } | Answer::Text { .. }) {
        let tool = tools::find(&mine.account, &call.call.name);
        mine.who.may_allow(tool.is_some_and(|tool| tool.is_lasting(&call.call.input)))?;
    }
    match (&call.waits_for, &answer) {
        (Some(waits_for), Answer::AllowOnce | Answer::AllowInConversation | Answer::AllowAlways)
            if !waits_for.decided_by().is_empty() =>
        {
            let who = hub_words::listed(waits_for.decided_by());
            return Err(ApiError::new(ProblemCode::NeedsPermission, format!("Only {who} can allow this")));
        }
        (Some(WaitsFor::Approval { can_always: false, .. }), Answer::AllowAlways) => {
            return Err(ApiError::bad_request("This needs approval each time"));
        }
        (Some(WaitsFor::Approval { .. }), _) => {}
        (Some(WaitsFor::Question { .. }), Answer::Text { .. } | Answer::Deny { .. }) => {}
        (Some(WaitsFor::Question { .. }), _) => return Err(ApiError::bad_request("Enter an answer")),
        (Some(WaitsFor::WhoSees { .. }), Answer::SeenBy { viewers }) => {
            let groups = &mine.account.groups;
            if let Viewers::Audience(Audience::Circle(id)) = viewers
                && groups.get(*id).is_none()
            {
                return Err(ApiError::bad_request("Choose a group you're in"));
            }
        }
        (Some(WaitsFor::WhoSees { .. }), Answer::Text { .. } | Answer::Deny { .. }) => {}
        (Some(WaitsFor::WhoSees { .. }), _) => return Err(ApiError::bad_request("Choose who can see it")),
        (Some(WaitsFor::Folder { .. }), Answer::Folder { computer }) => {
            let computer = usable(&mine, computer.clone()).await?;
            mine.account.also_work_there(&mine.talk(call.conversation).await?, &computer).await?;
            let answer = Answer::Folder { computer };
            return save_answer(&mine, id, &serde_json::to_value(answer).map_err(ApiError::internal)?).await;
        }
        (Some(WaitsFor::Folder { .. }), Answer::Text { .. } | Answer::Deny { .. }) => {}
        (Some(WaitsFor::Folder { .. }), _) => return Err(ApiError::bad_request("Choose a folder")),
        (Some(WaitsFor::Preview { .. }), Answer::AllowOnce | Answer::Text { .. } | Answer::Deny { .. }) => {}
        (Some(WaitsFor::Preview { .. }), _) => return Err(ApiError::bad_request("Apply or discard this change")),
        (
            Some(WaitsFor::TakeOver { .. } | WaitsFor::Connect { .. }),
            Answer::AllowOnce | Answer::Text { .. } | Answer::Deny { .. },
        ) => {}
        (Some(WaitsFor::Form { form }), Answer::Filled { answers }) => {
            if let Some(field) = form.missing(answers) {
                return Err(ApiError::bad_request(format!("Fill in “{field}”")));
            }
        }
        (Some(WaitsFor::Form { .. }), Answer::Text { .. } | Answer::Deny { .. }) => {}
        (Some(WaitsFor::Form { .. }), _) => return Err(ApiError::bad_request("Fill in the form or choose Skip")),
        // It is one question for everything that needs the same sign-in, so one answer is enough.
        (Some(WaitsFor::SignIn(sign_in)), Answer::Deny { .. }) if !sign_in.site.is_empty() => {
            mine.account.stay_out(&sign_in.site, &answer).await?;
            return Ok(Json(()));
        }
        (Some(WaitsFor::SignIn(_)), Answer::Text { .. } | Answer::Deny { .. }) => {}
        // Whether they are in is up to the hub, see `end_sign_in`.
        (Some(WaitsFor::SignIn(_)), _) => return Err(ApiError::bad_request("Sign in first")),
        _ => return Err(ApiError::not_found()),
    }
    save_answer(&mine, id, &serde_json::to_value(answer).map_err(ApiError::internal)?).await
}

// Websites that somebody is signed in to, and the page that is open

impl From<WebsiteError> for ApiError {
    fn from(error: WebsiteError) -> Self {
        match error {
            WebsiteError::NotFound | WebsiteError::Closed => Self::new(ProblemCode::NotFound, error.to_string()),
            WebsiteError::NoAddress | WebsiteError::Page(_) => Self::bad_request(error.to_string()),
            WebsiteError::Database(error) => Self::internal(error),
            WebsiteError::Other(error) => Self::internal(format!("{error:#}")),
        }
    }
}

async fn websites(mine: Mine) -> Reply<Vec<Website>> {
    Ok(Json(mine.account.websites().await?))
}

async fn begin_sign_in(mine: Mine, new: Sent<BeginSignIn>) -> Reply<Website> {
    Ok(Json(mine.account.begin_sign_in(new?.0).await?))
}

async fn change_website(mine: Mine, Path(id): Path<Uuid>, change: Sent<ChangeWebsite>) -> Reply<Website> {
    Ok(Json(mine.account.change_website(id, change?.0).await?))
}

async fn end_sign_in(mine: Mine, Path(id): Path<Uuid>) -> Reply<Website> {
    Ok(Json(mine.account.end_sign_in(id).await?))
}

async fn cancel_sign_in(mine: Mine, Path(id): Path<Uuid>) -> Reply<()> {
    Ok(Json(mine.account.cancel_sign_in(id).await?))
}

async fn forget_website(mine: Mine, Path(id): Path<Uuid>) -> Reply<()> {
    Ok(Json(mine.account.forget_website(id).await?))
}

/// The page that is open in a conversation of this person, or on which they sign in. Nobody else gets to it.
async fn page(mine: &Mine, id: Uuid) -> Result<View, ApiError> {
    let account = &mine.account;
    if account.books.talk(id).await?.is_none() && !account.is_my_website(id).await? {
        return Err(ApiError::not_found());
    }
    account.hub.browsers.view(id).await.ok_or_else(ApiError::not_found)
}

async fn use_page(mine: Mine, Path(id): Path<Uuid>, hands: Sent<Vec<Hand>>) -> Reply<()> {
    let view = page(&mine, id).await?;
    if !view.is_private() {
        // Until somebody takes over, the AI would read along.
        return Err(ApiError::bad_request("The assistant is using this page"));
    }
    let mut opens = false;
    for hand in hands?.0 {
        let press = |is_down| if is_down { Press::Down } else { Press::Up };
        match hand {
            Hand::Point { at, drags } => view.point(at, drags),
            Hand::Press { at, is_down, times } => {
                opens |= !is_down;
                view.press(press(is_down), at, times.into());
            }
            Hand::Scroll { at, by } => view.scroll(at, by),
            Hand::Key { key, text, held, is_down } => {
                opens |= key == "Enter" && !is_down;
                let held = Held { alt: held.alt, control: held.control, command: held.command, shift: held.shift };
                view.key(&key, text.as_deref(), held, press(is_down));
            }
            Hand::Write { text } => view.write(&text),
            Hand::Open { address } => view.open(&pages::complete(&address).ok_or(WebsiteError::NoAddress)?),
            Hand::Resize { width, height } => {
                let (width, height) = (width.clamp(320, 2560), height.clamp(240, 1600));
                view.set_size(Size { width, height, ..view.size() });
            }
            Hand::Back => view.back(),
            Hand::Reload => view.reload(),
            Hand::Passkey { id, answer } => view.give_passkey(id, answer.as_ref()),
        }
    }
    if opens {
        // Many websites open another window to sign in.
        let browsers = mine.account.hub.browsers.clone();
        tokio::spawn(async move { browsers.follow(id).await });
    }
    Ok(Json(()))
}

/// What a change that waits for somebody would do by now.
async fn preview(mine: Mine, Path(id): Path<Uuid>, Query(here): Query<Here>) -> Reply<Preview> {
    let call = mine.account.books.call(id).await?.filter(|call| call.answer.is_none());
    if !call.is_some_and(|call| matches!(call.waits_for, Some(WaitsFor::Preview { .. }))) {
        return Err(ApiError::not_found());
    }
    let planned = mine.account.books.planned(id).await?.ok_or_else(ApiError::not_found)?;
    let zone = hub_dates::time_zone(&here.time_zone).map_err(|error| ApiError::bad_request(error.to_string()))?;
    let (preview, is_outdated) =
        futures::join!(planned.preview_at(&mine.account, zone, here.clock_24), planned.is_outdated(&mine.account));
    let preview = preview.map_err(|failure| ApiError::internal(failure.0))?;
    Ok(Json(Preview { is_outdated: is_outdated.map_err(ApiError::internal)?, ..preview }))
}

async fn save_answer(mine: &Mine, call: Uuid, answer: &serde_json::Value) -> Reply<()> {
    let conversation = mine.account.books.answer_call(call, answer).await?.ok_or_else(ApiError::not_found)?;
    mine.account.nudge(conversation);
    Ok(Json(()))
}

async fn computer_result(AtWork(mine): AtWork, Path(id): Path<Uuid>, result: Sent<ComputerResult>) -> Reply<()> {
    mine.account.computer_result(mine.who.device_id, id, result?.0).await.map(Json)
}

async fn computer_command(AtWork(mine): AtWork, command: Sent<RunningCommand>) -> Reply<()> {
    mine.account.computer_command(mine.who.device_id, command?.0).await.map(Json)
}

async fn computer_news(AtWork(mine): AtWork, Path(id): Path<Uuid>, news: Sent<ComputerNews>) -> Reply<()> {
    mine.account.computer_news(mine.who.device_id, id, news?.0).await.map(Json)
}

/// Gives a computer the work that waits for it.
async fn computer_ready(at_work: AtWork, ready: Sent<ComputerReady>) -> Reply<Vec<ComputerCall>> {
    let is_lent = at_work.is_lent();
    let mine = at_work.0;
    let calls = mine.account.computer_ready(mine.who.device_id, ready?.0, is_lent).await.map_err(ApiError::internal)?;
    if !is_lent {
        // Now that it is known which one it is, it hears who else may use it.
        mine.agents.lending_changed().await;
    }
    Ok(Json(calls))
}

async fn computer_events(State(gate): State<Gate>, at_work: AtWork) -> Events {
    let is_lent = at_work.is_lent();
    let mine = at_work.0;
    let (events, connected) = mine.account.connect_computer(mine.who.device_id, is_lent);
    let events = UnboundedReceiverStream::new(events).inspect(move |_| {
        // Lasts as long as the stream.
        let _connected = &connected;
    });
    tell_all(&gate, &mine, events)
}

async fn computer_told(AtWork(mine): AtWork, Path(id): Path<Uuid>, told: Sent<Told>) -> Reply<()> {
    if mine.account.computer_told(mine.who.device_id, id, told?.0) { Ok(Json(())) } else { Err(ApiError::not_found()) }
}

/// A file that this computer was told to fetch.
async fn open_parcel(AtWork(mine): AtWork, Path(id): Path<Uuid>) -> Result<body::Body, ApiError> {
    mine.account.unpack(mine.who.device_id, id).await.ok_or_else(ApiError::not_found)?.map_err(ApiError::from)
}

/// A file that this computer was told to send. It can be as large as the hub said before.
async fn fill_parcel(AtWork(mine): AtWork, Path(id): Path<Uuid>, body: body::Body) -> Reply<()> {
    mine.account.fill(mine.who.device_id, id, body).await.ok_or_else(ApiError::not_found)??;
    Ok(Json(()))
}

// The person's computers, for their apps

impl From<NotDone> for ApiError {
    fn from(error: NotDone) -> Self {
        match error {
            NotDone::NoSuchComputer => Self::not_found(),
            NotDone::Hub(error) => Self::internal(error),
            other => Self::refused(other.to_string()),
        }
    }
}

/// Those that people take care of themselves. The hub is always there, and they have nothing to choose on it.
async fn computers(mine: Mine) -> Reply<Vec<KnownComputer>> {
    let mut all = mine.account.known_computers().await.map_err(ApiError::internal)?;
    all.retain(|computer| computer.id != THE_HUB);
    let mut used = mine.agents.who_uses(&mine.account).await.map_err(ApiError::internal)?;
    for computer in all.iter_mut().filter(|computer| computer.lent_by.is_none()) {
        computer.open_to = mine.account.hub.lending.open_to(mine.who.user_id, computer.id);
        computer.used_now = used.remove(&computer.id).unwrap_or_default();
    }
    Ok(Json(all))
}

/// Says who else may use a computer. The assistant can do that as well, because it always has to ask for this first.
async fn open_computer(mine: Mine, Path(id): Path<Uuid>, open: Sent<OpenComputer>) -> Reply<()> {
    let OpenComputer { audience: to } = open?.0;
    if let Audience::Circle(id) = to {
        let circles = mine.agents.0.private_homes.circles();
        circles.for_person(id, mine.who.person_id).ok_or_else(ApiError::not_found)?;
    }
    mine.agents.lend(&mine.account, id, mine.who.device_id, to).await?;
    Ok(Json(()))
}

async fn ask_computer(mine: Mine, Path(id): Path<Uuid>, ask: Sent<Ask>) -> Reply<serde_json::Value> {
    in_person(&mine)?;
    Ok(Json(mine.account.ask_computer(id, ask?.0).await?))
}

/// Puts something that the AI has made among the person's own files.
async fn keep_file(mine: Mine, Path(id): Path<Uuid>, keep: Sent<KeepFile>) -> Reply<Kept> {
    let KeepFile { folder, path } = keep?.0;
    let viewer = mine.account.hub.files.viewer(mine.who.user_id, mine.who.person_id, false).await?;
    Ok(Json(mine.account.keep_from(id, &folder, &path, &viewer).await?))
}

/// What the AI may do on a computer is up to people.
fn in_person(mine: &Mine) -> Result<(), ApiError> {
    if mine.who.is_assistant { Err(ApiError::refused("Only people can choose this")) } else { Ok(()) }
}

// Projects

impl From<ProjectError> for ApiError {
    fn from(error: ProjectError) -> Self {
        match error {
            ProjectError::NotFound => Self::not_found(),
            ProjectError::NotYours => Self::refused(error.to_string()),
            ProjectError::Home(error) => error.into(),
            ProjectError::Database(error) => error.into(),
            ProjectError::Wiki(error) => error.into(),
            other => Self::bad_request(other.to_string()),
        }
    }
}

async fn all_projects(mine: Mine) -> Reply<Vec<Project>> {
    Ok(Json(mine.account.projects().await?))
}

async fn make_project(mine: Mine, new: Sent<NewProject>) -> Reply<Project> {
    let mut new = new?.0;
    if let Some(computer) = new.computer {
        new.computer = Some(usable(&mine, computer).await?);
    }
    Ok(Json(mine.account.make_project(new, true).await?))
}

/// The computer of an app that offers it has already asked whoever sits there. Another one says itself whether it can be
/// used. An empty folder stops the work there, which any app can do.
async fn usable(mine: &Mine, computer: Computer) -> Result<Computer, ApiError> {
    in_person(mine)?;
    if computer.device_id == mine.who.device_id || computer.folder.is_empty() {
        return Ok(computer);
    }
    Ok(mine.account.use_computer(computer).await?)
}

async fn change_project(mine: Mine, Path(id): Path<Uuid>, change: Sent<ProjectChange>) -> Reply<Project> {
    let mut change = change?.0;
    if let Some(computer) = change.computer {
        change.computer = Some(usable(&mine, computer).await?);
    }
    if let Some(place) = change.also_on {
        change.also_on = Some(usable(&mine, place).await?);
    }
    Ok(Json(mine.account.change_project(id, change, true).await?))
}

async fn remove_project(mine: Mine, Path(id): Path<Uuid>) -> Reply<DeletedBy> {
    Ok(Json(DeletedBy { change: mine.account.remove_project(id).await? }))
}

async fn project_things(mine: Mine, Path(id): Path<Uuid>) -> Reply<Vec<ProjectThing>> {
    Ok(Json(mine.account.things_of(id).await?))
}

async fn add_things(mine: Mine, Path(id): Path<Uuid>, add: Sent<AddThings>) -> Reply<Vec<ProjectThing>> {
    mine.account.add_to_project(id, &add?.0.things).await?;
    Ok(Json(mine.account.things_of(id).await?))
}

async fn take_thing_out(mine: Mine, Path((id, thing)): Path<(Uuid, Uuid)>) -> Reply<()> {
    Ok(Json(mine.account.take_out_of_project(id, thing).await?))
}

// Documents

/// Somebody wants what stands in a file in the wiki of those who can see it.
async fn read_for_the_wiki(mine: Mine, Path(file): Path<Uuid>) -> Reply<()> {
    if mine.account.models().is_empty() {
        return Err(ApiError::bad_request("Set up an AI model first"));
    }
    let added = mine.agents.read_for_the_wiki(&mine.account, file).await;
    Ok(Json(added?))
}

impl From<AddError> for ApiError {
    fn from(error: AddError) -> Self {
        match error {
            AddError::Files(FilesError::NotFound) => Self::not_found(),
            AddError::Files(FilesError::BadRequest(why)) | AddError::Empty(why) => Self::bad_request(why),
            AddError::Files(other) => anyhow::Error::from(other).into(),
            AddError::Other(error) => error.into(),
        }
    }
}

// Schedules

async fn schedules(mine: Mine) -> Reply<Vec<Schedule>> {
    Ok(Json(timer::list(&mine.account).await?.into_iter().map(|(schedule, _)| schedule).collect()))
}

/// Somebody has written down what they want. The AI works out the rest.
async fn add_task(mine: Mine, task: Sent<NewTask>) -> Reply<Schedule> {
    if mine.account.models().is_empty() {
        return Err(ApiError::bad_request("Set up an AI model first"));
    }
    let added = tasks::add(&mine.account, task?.0).await;
    added.map(Json).map_err(|error| ApiError::bad_request(error.to_string()))
}

/// A task from another hub. Says whether it is new here.
async fn bring_schedule(mine: Mine, task: Sent<Schedule>) -> Reply<bool> {
    let is_new = timer::bring(&mine.account, task?.0).await;
    is_new.map(Json).map_err(|error| ApiError::bad_request(error.to_string()))
}

/// Undoes what a task did in one of its times.
async fn undo_run(mine: Mine, Path(id): Path<Uuid>) -> Reply<Undone> {
    tasks::undo(&mine.account, id).await?.map(Json).ok_or_else(ApiError::not_found)
}

async fn change_schedule(mine: Mine, Path(id): Path<Uuid>, change: Sent<ScheduleChange>) -> Reply<Schedule> {
    let refused = |error: anyhow::Error| ApiError::bad_request(error.to_string());
    let mut change = change?.0;
    if let Some(model) = change.model.take() {
        let model = Some(model.as_str()).filter(|name| !name.is_empty());
        let schedule = timer::set_model(&mine.account, id, model).await.map_err(refused)?;
        if change == ScheduleChange::default() {
            return Ok(Json(schedule));
        }
    }
    timer::change(&mine.account, id, change, None).await.map(Json).map_err(refused)
}

async fn remove_schedule(mine: Mine, Path(id): Path<Uuid>) -> Reply<DeletedBy> {
    let change = mine.account.remove_task(id).await?.ok_or_else(ApiError::not_found)?;
    Ok(Json(DeletedBy { change }))
}

// What comes in, and what the AI does about it

#[derive(Deserialize)]
struct ComesIn {
    topic: Topic,
}

async fn handling_of(mine: Mine, Query(ComesIn { topic }): Query<ComesIn>) -> Reply<Handling> {
    Ok(Json(handling::show(&mine.account, &topic).await?))
}

/// What it did about one thing, such as a conversation by mail.
async fn handled(mine: Mine, Path((kind, id)): Path<(String, String)>) -> Reply<Vec<Handled>> {
    let thing = handling::thing(&kind, id).ok_or_else(ApiError::not_found)?;
    Ok(Json(handling::about(&mine.account, &thing).await?))
}

// What the AI does without being asked

async fn ideas(mine: Mine) -> Reply<Ideas> {
    Ok(Json(ideas::ideas(&mine.account).await?))
}

async fn choose_autonomy(mine: Mine, settings: Sent<AutonomySettings>) -> Reply<()> {
    ideas::choose(&mine.account, &settings?.0).await?;
    Ok(Json(()))
}

/// How much it does in one area or mailbox.
async fn choose_level(mine: Mine, level: Sent<ChooseLevel>) -> Reply<()> {
    let level = level?.0;
    if level.level == Some(Autonomy::WorksFreely) && mine.account.models().is_empty() {
        return Err(ApiError::bad_request("Set up an AI model first"));
    }
    ideas::choose_level(&mine.account, level).await?;
    Ok(Json(()))
}

async fn choose_for_the_household(
    State(agents): State<Agents>,
    _: Administrator,
    household: Sent<HouseholdAutonomy>,
) -> Reply<()> {
    ideas::choose_for_the_household(&agents.0.shared, household?.0).map_err(ApiError::bad_request)?;
    Ok(Json(()))
}

async fn answer_idea(mine: Mine, Path(id): Path<Uuid>, answer: Sent<Answer>) -> Reply<()> {
    let answer = answer?.0;
    let account = ideas::whose(&mine.account, id).await?.ok_or_else(ApiError::not_found)?;
    if ideas::answer(&account, id, &answer).await? { Ok(Json(())) } else { Err(ApiError::not_found()) }
}

/// Undoes what the AI did without being asked. For what is about the household, everyone at home can do that.
async fn undo_idea(mine: Mine, Path(id): Path<Uuid>) -> Reply<Undone> {
    let account = ideas::whose(&mine.account, id).await?.ok_or_else(ApiError::not_found)?;
    ideas::undo(&account, id).await?.map(Json).ok_or_else(ApiError::not_found)
}

/// A second look before something goes out to others.
async fn check_sharing(mine: Mine, what: Sent<AboutToShare>) -> Reply<Checked> {
    Ok(Json(doubts::look(&mine.account, &what?.0).await?))
}

async fn answer_doubt(mine: Mine, Path(id): Path<Uuid>, chose: Sent<AfterDoubt>) -> Reply<()> {
    if doubts::answer(&mine.account, id, chose?.0).await? { Ok(Json(())) } else { Err(ApiError::not_found()) }
}

/// Somebody wants to know now, so it does not matter what time it is or how much was suggested today.
async fn look_around(mine: Mine) -> Reply<LookedAround> {
    let found = ideas::look_around(&mine.account).await.map_err(|error| {
        let error = error.to_string();
        let mut words = error.chars();
        let first = words.next().map(|first| first.to_uppercase().to_string()).unwrap_or_default();
        ApiError::bad_request(format!("{first}{}", words.as_str()))
    })?;
    Ok(Json(LookedAround { found }))
}

// Notifications

async fn notifications(mine: Mine) -> Reply<Vec<Notification>> {
    Ok(Json(mine.account.books.notifications().await?))
}

#[derive(Deserialize)]
struct Read {
    ids: Vec<Uuid>,
}

async fn read_notifications(mine: Mine, read: Sent<Read>) -> Reply<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "update notifications set read_at = now() where id = any($1) and read_at is null returning id",
    )
    .bind(&read?.ids)
    .fetch_all(&mine.account.books.pool)
    .await?;
    if !ids.is_empty() {
        mine.account.emit(AiEvent::NotificationsRead { ids });
    }
    Ok(Json(()))
}

async fn looks_at(mine: Mine, now: Sent<InView>) -> Reply<()> {
    let Json(InView { conversation, also }) = now?;
    mine.account.looks_at(mine.who.device_id, conversation.into_iter().chain(also).collect());
    Ok(Json(()))
}

// Permissions

async fn tidy_now(State(agents): State<Agents>, mine: Mine) -> Reply<()> {
    tidy::tidy(&mine.account).await?;
    tidy::tidy(&agents.keeper().await?).await?;
    for group in mine.account.groups.all() {
        if let Some(keeper) = agents.keeper_if_needed(group.id).await? {
            tidy::tidy(&keeper).await?;
        }
    }
    Ok(Json(()))
}

async fn permissions(mine: Mine) -> Reply<Vec<Permission>> {
    let rows = "select key, created_at from permissions where conversation_id is null order by key";
    let rows: Vec<(String, SqlTimestamp)> = sqlx::query_as(rows).fetch_all(&mine.account.books.pool).await?;
    let shown = |(key, at): (String, SqlTimestamp)| Permission {
        about: crate::tools::about_permission(&key),
        key,
        created_at: at.to_jiff(),
    };
    Ok(Json(rows.into_iter().map(shown).collect()))
}

#[derive(Deserialize)]
struct PermissionKey {
    key: String,
}

async fn take_permission(mine: Mine, permission: Sent<PermissionKey>) -> Reply<()> {
    Ok(Json(mine.account.disallow(&permission?.key).await?))
}

// Going back in what only they see

async fn restore_points(mine: Mine) -> Reply<Vec<RestorePoint>> {
    Ok(Json(mine.account.private.restore_points.list().await?))
}

async fn restore(mine: Mine, Path(id): Path<Uuid>) -> Reply<RestorePoint> {
    Ok(Json(mine.account.private.restore_points.restore(id).await?))
}
