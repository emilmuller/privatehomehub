use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use hub_protocol::{
    Destination, File, ProblemCode,
    accounts::{BeginSignIn, FinishSignIn, Service, SignInPage},
    mail::{
        AboutAddress, AnswerInvitation, Away, ChangeThreads, Counts, Deed, Draft, DraftContent, Erase, Erased,
        FileLook, FindNews, FindThreads, FoundService, Invitation, LARGEST_MAIL, Label, MailActivity, MailNews,
        MailPage, Mailbox, MailboxDetails, NewDraft, NewLabel, NewMailbox, NewRule, Overview, Party, Rule, RuleDetails,
        SendDraft, StopSubscription, Subscription, Template, TemplateContent, Thread, Threads, TriedRule, Wish,
    },
    papers::Paper,
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Mail, MailError, Reader};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    mail: Mail,
}

/// Every request opens only the mail of whoever makes it.
pub fn router(gate: Gate, mail: Mail) -> Router {
    Router::new()
        .route("/mail/services", get(services))
        .route("/mail/services/find", post(find_service))
        .route("/mail/accounts/begin", post(begin_sign_in))
        .route("/mail/accounts/finish", post(finish_sign_in))
        .route("/mail/mailboxes", get(mailboxes).post(add_mailbox))
        .route("/mail/mailboxes/{id}", put(change_mailbox).delete(remove_mailbox))
        .route("/mail/mailboxes/{id}/away", put(set_away))
        .route("/mail/look", post(look_now))
        .route("/mail/counts", get(counts))
        .route("/mail/news", post(news))
        .route("/mail/overview", get(overview))
        .route("/mail/activity", get(activity))
        .route("/mail/threads/find", post(find))
        .route("/mail/threads/change", post(change))
        .route("/mail/threads/erase", post(erase))
        .route("/mail/threads/{id}", get(thread))
        .route("/mail/threads/{id}/history", get(history))
        .route("/mail/threads/{id}/summarize", post(summarize))
        .route("/mail/threads/{id}/unsubscribe", post(unsubscribe))
        .route("/mail/threads/{id}/remember", post(remember))
        .route("/mail/mails/{id}/page", get(page))
        .route("/mail/mails/{id}/pictures", post(show_pictures))
        .route("/mail/mails/{id}/pictures/{number}", get(picture))
        .route("/mail/mails/{id}/files/{index}", get(file))
        .route("/mail/mails/{id}/files/{index}/keep", post(keep_file))
        .route("/mail/mails/{id}/files/{index}/look", get(look))
        .route("/mail/mails/{id}/files/{index}/look/{page}/{size}", get(look_at))
        .route("/mail/mails/{id}/invitation", post(answer_invitation).delete(take_back_answer))
        .route("/mail/labels", get(labels).post(add_label))
        .route("/mail/labels/{id}", put(change_label).delete(remove_label))
        .route("/mail/rules", get(rules).post(add_rule))
        .route("/mail/rules/try", post(try_rule))
        .route("/mail/rules/{id}", put(change_rule).delete(remove_rule))
        .route("/mail/subscriptions", get(subscriptions))
        .route("/mail/subscriptions/stop", post(stop_subscription))
        .route("/mail/templates", get(templates).post(add_template))
        .route("/mail/templates/{id}", put(change_template).delete(remove_template))
        .route("/mail/people", get(people))
        .route("/mail/about-address", get(about_address))
        .route("/mail/drafts", get(drafts).post(begin_draft))
        .route("/mail/drafts/{id}", get(draft).put(change_draft).delete(remove_draft))
        .route("/mail/drafts/{id}/write", post(write))
        .route("/mail/drafts/{id}/send", post(send))
        .route("/mail/drafts/{id}/stop", post(stop_sending))
        .route("/mail/drafts/{id}/restore", post(restore_draft))
        .route("/mail/drafts/{id}/files/hub/{file}", post(attach_from_hub))
        .route("/mail/drafts/{id}/files/{index}", delete(detach))
        .route("/mail/drafts/{id}/files", post(attach).layer(DefaultBodyLimit::max(LARGEST_MAIL as usize)))
        .with_state(RouterState { gate, mail })
}

impl From<MailError> for ApiError {
    fn from(error: MailError) -> Self {
        match error {
            MailError::NotFound | MailError::Accounts(hub_accounts::Error::NotFound) => Self::not_found(),
            MailError::Invalid(why) | MailError::Service(why) => Self::bad_request(why),
            MailError::Accounts(hub_accounts::Error::SignIn(why) | hub_accounts::Error::Later(why)) => {
                Self::bad_request(why)
            }
            MailError::NotAllowed { address, access } => Self::new(ProblemCode::NotAllowed, access.refusal(&address)),
            MailError::Accounts(error) => Self::internal(error),
            MailError::Files(error) => error.into(),
            MailError::Papers(error) => error.into(),
            MailError::Contacts(error) => error.into(),
            MailError::Calendar(error) => error.into(),
            MailError::Home(error) => error.into(),
            MailError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;
type Done = Result<StatusCode, ApiError>;

fn reader(me: &SignedIn) -> Reader {
    Reader { user: me.user_id, person: me.person_id, is_assistant: me.is_assistant }
}

async fn services(State(mail): State<Mail>, _: SignedIn) -> Json<Vec<Service>> {
    Json(mail.services())
}

async fn find_service(State(mail): State<Mail>, _: SignedIn, Body(email): Body<String>) -> Reply<FoundService> {
    Ok(Json(mail.find_service(&email).await?))
}

async fn begin_sign_in(State(mail): State<Mail>, me: SignedIn, Body(wanted): Body<BeginSignIn>) -> Reply<SignInPage> {
    Ok(Json(mail.begin_sign_in(reader(&me), &wanted)?))
}

async fn finish_sign_in(State(mail): State<Mail>, me: SignedIn, Body(finish): Body<FinishSignIn>) -> Reply<Mailbox> {
    Ok(Json(mail.finish_sign_in(reader(&me), &finish).await?))
}

async fn mailboxes(State(mail): State<Mail>, me: SignedIn) -> Reply<Vec<Mailbox>> {
    Ok(Json(mail.mailboxes(reader(&me)).await?))
}

async fn add_mailbox(State(mail): State<Mail>, me: SignedIn, Body(new): Body<NewMailbox>) -> Reply<Mailbox> {
    Ok(Json(mail.add_mailbox(reader(&me), new).await?))
}

async fn change_mailbox(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(details): Body<MailboxDetails>,
) -> Reply<Mailbox> {
    Ok(Json(mail.change_mailbox(reader(&me), id, &details).await?))
}

async fn set_away(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(away): Body<Option<Away>>,
) -> Reply<Mailbox> {
    Ok(Json(mail.set_away(reader(&me), id, away.as_ref()).await?))
}

async fn remove_mailbox(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    mail.remove_mailbox(reader(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn look_now(State(mail): State<Mail>, me: SignedIn) -> Done {
    mail.look_now(reader(&me))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn counts(State(mail): State<Mail>, me: SignedIn) -> Reply<Counts> {
    Ok(Json(mail.counts(reader(&me)).await?))
}

async fn find(State(mail): State<Mail>, me: SignedIn, Body(find): Body<FindThreads>) -> Reply<Threads> {
    Ok(Json(mail.find(reader(&me), &find).await?))
}

async fn news(State(mail): State<Mail>, me: SignedIn, Body(find): Body<FindNews>) -> Reply<MailNews> {
    Ok(Json(mail.news(reader(&me), &find).await?))
}

async fn change(State(mail): State<Mail>, me: SignedIn, Body(change): Body<ChangeThreads>) -> Done {
    mail.change(reader(&me), &change).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn erase(State(mail): State<Mail>, me: SignedIn, Body(what): Body<Erase>) -> Reply<Erased> {
    Ok(Json(mail.erase(reader(&me), &what).await?))
}

async fn overview(State(mail): State<Mail>, me: SignedIn) -> Reply<Overview> {
    Ok(Json(mail.overview(reader(&me)).await?))
}

#[derive(Deserialize)]
struct AskedActivity {
    before: Option<i64>,
}

async fn activity(State(mail): State<Mail>, me: SignedIn, Query(asked): Query<AskedActivity>) -> Reply<MailActivity> {
    Ok(Json(mail.activity(reader(&me), asked.before).await?))
}

async fn history(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Vec<Deed>> {
    Ok(Json(mail.history(reader(&me), id).await?))
}

async fn summarize(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Thread> {
    Ok(Json(mail.summarize(reader(&me), id).await?))
}

async fn thread(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Thread> {
    Ok(Json(mail.thread(reader(&me), id).await?))
}

async fn unsubscribe(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    mail.unsubscribe(reader(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remember(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Paper> {
    Ok(Json(mail.remember(reader(&me), id).await?))
}

async fn page(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<MailPage> {
    Ok(Json(mail.page(reader(&me), id).await?))
}

async fn show_pictures(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    mail.show_pictures(reader(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Never as what the sender says it is, so that nothing shows it as a page of the hub.
fn as_bytes(content: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "application/octet-stream")], content).into_response()
}

async fn picture(
    State(mail): State<Mail>,
    me: SignedIn,
    Path((id, number)): Path<(Uuid, u32)>,
) -> Result<Response, ApiError> {
    Ok(as_bytes(mail.picture(reader(&me), id, number).await?))
}

async fn file(
    State(mail): State<Mail>,
    me: SignedIn,
    Path((id, index)): Path<(Uuid, u32)>,
) -> Result<Response, ApiError> {
    Ok(as_bytes(mail.file(reader(&me), id, index).await?.1))
}

async fn look(State(mail): State<Mail>, me: SignedIn, Path((id, index)): Path<(Uuid, u32)>) -> Reply<FileLook> {
    Ok(Json(mail.look(reader(&me), id, index).await?))
}

async fn look_at(
    State(mail): State<Mail>,
    me: SignedIn,
    Path((id, index, page, size)): Path<(Uuid, u32, u32, String)>,
) -> Result<Response, ApiError> {
    Ok(as_bytes(mail.look_at(reader(&me), id, index, page, size == "large").await?))
}

async fn keep_file(
    State(mail): State<Mail>,
    me: SignedIn,
    Path((id, index)): Path<(Uuid, u32)>,
    Body(to): Body<Destination>,
) -> Reply<File> {
    Ok(Json(mail.keep_file(reader(&me), id, index, to).await?))
}

#[derive(Deserialize)]
struct Beginning {
    beginning: String,
}

async fn people(State(mail): State<Mail>, me: SignedIn, Query(query): Query<Beginning>) -> Reply<Vec<Party>> {
    Ok(Json(mail.people(reader(&me), &query.beginning).await?))
}

#[derive(Deserialize)]
struct WhichAddress {
    address: String,
    #[serde(default)]
    name: String,
}

async fn about_address(
    State(mail): State<Mail>,
    me: SignedIn,
    Query(WhichAddress { address, name }): Query<WhichAddress>,
) -> Reply<AboutAddress> {
    Ok(Json(mail.about(reader(&me), &address, &name).await?))
}

async fn drafts(State(mail): State<Mail>, me: SignedIn) -> Reply<Vec<Draft>> {
    Ok(Json(mail.drafts(reader(&me)).await?))
}

async fn draft(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Draft> {
    Ok(Json(mail.draft(reader(&me), id).await?))
}

async fn begin_draft(State(mail): State<Mail>, me: SignedIn, Body(new): Body<NewDraft>) -> Reply<Draft> {
    Ok(Json(mail.begin_draft(reader(&me), new).await?))
}

async fn change_draft(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(content): Body<DraftContent>,
) -> Reply<Draft> {
    Ok(Json(mail.change_draft(reader(&me), id, content).await?))
}

async fn remove_draft(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    mail.remove_draft(reader(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_draft(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Draft> {
    Ok(Json(mail.restore_draft(reader(&me), id).await?))
}

async fn write(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>, Body(wish): Body<Wish>) -> Reply<Draft> {
    Ok(Json(mail.write(reader(&me), id, &wish).await?))
}

async fn send(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(how): Body<SendDraft>,
) -> Reply<Draft> {
    Ok(Json(mail.send(reader(&me), id, how).await?))
}

async fn answer_invitation(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(said): Body<AnswerInvitation>,
) -> Reply<Invitation> {
    Ok(Json(mail.answer_invitation(reader(&me), id, said).await?))
}

async fn take_back_answer(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Invitation> {
    Ok(Json(mail.take_back_answer(reader(&me), id).await?))
}

async fn stop_sending(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Draft> {
    Ok(Json(mail.stop_sending(reader(&me), id).await?))
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn attach(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(named): Query<Named>,
    headers: HeaderMap,
    content: Bytes,
) -> Reply<Draft> {
    let mime = headers.get(header::CONTENT_TYPE).and_then(|mime| mime.to_str().ok());
    let mime = mime.unwrap_or("application/octet-stream");
    Ok(Json(mail.attach(reader(&me), id, &named.name, mime, &content).await?))
}

async fn attach_from_hub(State(mail): State<Mail>, me: SignedIn, Path((id, file)): Path<(Uuid, Uuid)>) -> Reply<Draft> {
    Ok(Json(mail.attach_from_hub(reader(&me), id, file).await?))
}

async fn detach(State(mail): State<Mail>, me: SignedIn, Path((id, index)): Path<(Uuid, u32)>) -> Reply<Draft> {
    Ok(Json(mail.detach(reader(&me), id, index).await?))
}

async fn labels(State(mail): State<Mail>, me: SignedIn) -> Reply<Vec<Label>> {
    Ok(Json(mail.labels(reader(&me)).await?))
}

async fn add_label(State(mail): State<Mail>, me: SignedIn, Body(new): Body<NewLabel>) -> Reply<Label> {
    Ok(Json(mail.add_label(reader(&me), &new).await?))
}

async fn change_label(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(new): Body<NewLabel>,
) -> Reply<Label> {
    Ok(Json(mail.change_label(reader(&me), id, &new).await?))
}

async fn remove_label(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    mail.remove_label(reader(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn rules(State(mail): State<Mail>, me: SignedIn) -> Reply<Vec<Rule>> {
    Ok(Json(mail.rules(reader(&me)).await?))
}

async fn add_rule(State(mail): State<Mail>, me: SignedIn, Body(new): Body<NewRule>) -> Reply<Rule> {
    Ok(Json(mail.add_rule(reader(&me), &new).await?))
}

async fn try_rule(State(mail): State<Mail>, me: SignedIn, Body(details): Body<RuleDetails>) -> Reply<TriedRule> {
    Ok(Json(mail.try_rule(reader(&me), &details).await?))
}

async fn change_rule(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(details): Body<RuleDetails>,
) -> Reply<Rule> {
    Ok(Json(mail.change_rule(reader(&me), id, &details).await?))
}

async fn remove_rule(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    mail.remove_rule(reader(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn subscriptions(State(mail): State<Mail>, me: SignedIn) -> Reply<Vec<Subscription>> {
    Ok(Json(mail.subscriptions(reader(&me)).await?))
}

async fn stop_subscription(State(mail): State<Mail>, me: SignedIn, Body(stop): Body<StopSubscription>) -> Done {
    mail.stop_subscription(reader(&me), &stop).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn templates(State(mail): State<Mail>, me: SignedIn) -> Reply<Vec<Template>> {
    Ok(Json(mail.templates(reader(&me)).await?))
}

async fn add_template(State(mail): State<Mail>, me: SignedIn, Body(content): Body<TemplateContent>) -> Reply<Template> {
    Ok(Json(mail.save_template(reader(&me), None, &content).await?))
}

async fn change_template(
    State(mail): State<Mail>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(content): Body<TemplateContent>,
) -> Reply<Template> {
    Ok(Json(mail.save_template(reader(&me), Some(id), &content).await?))
}

async fn remove_template(State(mail): State<Mail>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    mail.remove_template(reader(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}
