//! Invites others by mail to events in the calendar, and hears what they say (RFC 5546 and 6047). For those that somebody
//! else sends to the person, see [`crate::invitations`].
//!
//! The hub remembers what the guests of an event know about it. Whatever is different from that is news for them, however
//! it came about: in the app, by the assistant or in a calendar on a phone. The person decides whether it goes out
//! ([`Mail::tell_guests`]), as a mail like every other one, which they can still stop for a moment. The mail is written when
//! it leaves, so it says how the event is then. Only once it is out do the guests know ([`Mail::has_told`]).
//!
//! Only one person can invite others to an event, because the calendars of the guests listen to nobody else after that.

use std::collections::HashMap;

use hub_calendar::{
    CalendarError, Viewer,
    hosting::{Hosted, Letter, Replied, Says, replied},
};
use hub_protocol::{
    calendar::{self, When},
    mail::{
        Answer, Changed, DraftContent, DraftState, EventGuest, Guest, GuestAnswer, GuestList, Heard, MailAccess, News,
        Party, SendDraft, TellGuests, Tells,
    },
};
use jiff::{Timestamp, tz::TimeZone};
use jiff_sqlx::ToSqlx;
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result,
    content::{Content, Said},
    invalid,
    invitations::written,
    store::{DraftRow, MailboxRow, Store, from_word, word},
    write::escaped,
};

/// How many new answers the hub looks at together.
const TOGETHER: i64 = 50;

/// An event to which the person invites others.
#[derive(Debug, Clone, FromRow)]
struct HostedRow {
    event: Uuid,
    mailbox: Uuid,
    uid: String,
    occurrence: String,
    sequence: i32,
    moved_in: i32,
    says: Option<Json<Says>>,
    link: Option<String>,
}

const HOSTED: &str = "select event, mailbox, uid, occurrence, sequence, moved_in, says, link from hosted";

/// Somebody who has got an invitation.
#[derive(Debug, Clone, FromRow)]
struct GuestRow {
    event: Uuid,
    contact: Uuid,
    address: String,
    name: String,
    /// How the event is, as far as they know.
    says: Json<Says>,
    answer: Option<String>,
    words: String,
}

impl GuestRow {
    fn answer(&self) -> Option<Answer> {
        from_word(self.answer.as_deref()?)
    }

    fn party(&self) -> Party {
        Party::new(self.name.clone(), self.address.clone())
    }

    fn is_at(&self, party: &Party) -> bool {
        self.address.eq_ignore_ascii_case(&party.address)
    }
}

/// A mail that is about to tell somebody.
#[derive(Debug, Clone, FromRow)]
struct TellingRow {
    id: Uuid,
    event: Uuid,
    news: String,
    receivers: Json<Vec<Party>>,
}

/// What somebody has answered, in a mail.
#[derive(Debug, Clone, FromRow)]
struct AnswerRow {
    mail: Uuid,
    uid: String,
    occurrence: String,
    file: String,
    sender: Json<Party>,
    /// Whether nothing speaks against that it comes from whom it says.
    is_trusted: bool,
}

impl AnswerRow {
    fn says(&self, zone: &TimeZone) -> Option<Replied> {
        replied(&self.file, zone.iana_name().unwrap_or("UTC")).ok().flatten()
    }
}

const ANSWER: &str = "select a.mail, a.uid, a.occurrence, a.file, m.sender,
         (m.is_vouched or m.doubts = '[]' and m.is_proven is not false) as is_trusted
     from guest_answers a join mails m on m.id = a.mail";

/// An event with everything that the hub knows about its guests.
struct About {
    event: Uuid,
    /// How it is in the calendar. None if it is gone.
    now: Option<Hosted>,
    row: Option<HostedRow>,
    invited: Vec<GuestRow>,
    telling: Vec<TellingRow>,
}

/// Each of them once.
fn together(changed: impl Iterator<Item = Changed>) -> Vec<Changed> {
    changed.fold(vec![], |mut all, one| {
        if !all.contains(&one) {
            all.push(one);
        }
        all
    })
}

impl About {
    /// How the event is, as its guests should know it. None if nothing comes of it.
    fn says(&self) -> Option<Says> {
        let now = self.now.as_ref().filter(|now| !now.says.is_cancelled())?;
        let link = self.row.as_ref().and_then(|row| row.link.clone()).filter(|_| now.has_meeting);
        let mut says = now.says.clone();
        says.link = link;
        Some(says)
    }

    /// How it was in the last mail about it.
    fn known(&self) -> Option<&Says> {
        Some(&self.row.as_ref()?.says.as_ref()?.0)
    }

    /// What some of these guests do not know about it.
    fn changed_for(&self, fits: impl Fn(Uuid) -> bool) -> Vec<Changed> {
        let Some(now) = self.says() else { return vec![] };
        let guests = self.invited.iter().filter(|guest| fits(guest.contact));
        together(guests.flat_map(|guest| now.changed(&guest.says)))
    }

    fn is_over(&self, now: Timestamp, zone: &TimeZone) -> bool {
        let says = self.says();
        let ends_at = says.as_ref().or(self.known()).map(|says| says.ends_at(now, zone));
        ends_at.is_none_or(|ends_at| ends_at.is_some_and(|at| at <= now))
    }

    fn guests(&self) -> Vec<EventGuest> {
        let says = self.says();
        let is_on = says.is_some();
        let is_outdated = |row: &GuestRow| says.as_ref().is_some_and(|says| *says != row.says.0);
        let mut guests = vec![];
        for coming in self.now.iter().flat_map(|now| &now.guests) {
            let contact = &coming.contact;
            // Whoever has another address by now has not got it there.
            let is_theirs = |row: &&GuestRow| {
                let mut emails = contact.ways.emails.iter();
                row.contact == contact.id && emails.any(|way| way.value.trim().eq_ignore_ascii_case(&row.address))
            };
            let row = self.invited.iter().find(is_theirs);
            let news = match row {
                Some(_) if !is_on => Some(News::Cancel),
                Some(row) => is_outdated(row).then_some(News::Update),
                None => is_on.then_some(News::Invite),
            };
            let address = row.map(|row| row.address.as_str()).or(contact.ways.email());
            guests.push(EventGuest {
                contact: contact.id,
                name: contact.name.clone(),
                party: address.map(|address| Party::new(contact.name.clone(), address)),
                is_invited: row.is_some(),
                // Somebody at home can know better than their last mail.
                answer: coming.reply.and_then(as_answer),
                words: row.map(|row| row.words.clone()).unwrap_or_default(),
                news,
                is_on_its_way: false,
            });
        }
        for row in &self.invited {
            if guests.iter().any(|guest| guest.contact == row.contact) {
                continue;
            }
            let still_comes = is_on && self.now.as_ref().is_some_and(|now| now.unseen.contains(&row.contact));
            let news = match still_comes {
                true => is_outdated(row).then_some(News::Update),
                false => Some(News::Cancel),
            };
            guests.push(EventGuest {
                contact: row.contact,
                name: row.name.clone(),
                party: Some(row.party()),
                is_invited: true,
                answer: row.answer(),
                words: row.words.clone(),
                news,
                is_on_its_way: false,
            });
        }
        for guest in &mut guests {
            guest.is_on_its_way = guest.party.as_ref().is_some_and(|party| {
                let mut telling = self.telling.iter().filter(|one| from_word(&one.news) == guest.news);
                telling.any(|one| one.receivers.iter().any(|to| to.address.eq_ignore_ascii_case(&party.address)))
            });
        }
        guests
    }
}

/// An event whose guests know it differently.
pub(crate) type Outdated = (Uuid, GuestList);

/// What a mail tells the guests of an event.
pub(crate) struct Telling {
    tells: Tells,
    says: Says,
    sequence: i32,
    /// Whether it is at another time than in the last mail, so that nobody has answered about that yet.
    is_moved: bool,
    /// What those do not know who get it.
    changed: Vec<Changed>,
    /// Those who come, with what they said.
    guests: Vec<EventGuest>,
}

impl Telling {
    /// What it says for people, the same as a page, and the file that says it to their calendars.
    pub fn in_full(&self, host: &Party, words: &str, zone: &TimeZone) -> Result<(String, String, String)> {
        let guests: Vec<Guest> = self
            .guests
            .iter()
            .filter_map(|guest| {
                Some(Guest { party: guest.party.clone()?, answer: guest.answer.filter(|_| !self.is_moved) })
            })
            .collect();
        let is_cancelled = self.tells.news == News::Cancel;
        let letter =
            Letter { from: host, guests: &guests, sequence: self.sequence, is_cancelled, at: Timestamp::now() };
        let file = self.says.file(&letter, zone)?;
        let when = self.says.next(Timestamp::now(), zone);
        let (text, page) = self.for_people(host, words.trim(), &when);
        Ok((text, page, file))
    }

    pub fn is_cancelled(&self) -> bool {
        self.tells.news == News::Cancel
    }

    fn for_people(&self, host: &Party, words: &str, when: &When) -> (String, String) {
        let who = host.called();
        let did = match self.tells.news {
            News::Invite => format!("{who} invited you to this event."),
            News::Update => format!("{who} changed this event."),
            News::Cancel if self.says.original().is_some() => format!("{who} cancelled this event on this day."),
            News::Cancel => format!("{who} cancelled this event."),
        };
        let says = &self.says;
        let mut time = written(when);
        if let Some(repeats) = says.repeats() {
            time += &format!("\n{repeats}");
        }
        let mut facts = vec![("When", time, Changed::Time)];
        if !says.place().trim().is_empty() {
            facts.push(("Where", says.place().trim().to_owned(), Changed::Place));
        }
        if let Some(link) = &says.link {
            facts.push(("Video call", link.clone(), Changed::Place));
        }
        if !says.notes().trim().is_empty() {
            facts.push(("Notes", says.notes().trim().to_owned(), Changed::Notes));
        }
        let names = self.guests.iter().filter_map(|guest| Some(guest.party.as_ref()?.called()));
        let guests = std::iter::once(who).chain(names).collect::<Vec<_>>().join(", ");
        let (mut text, mut rows) = (String::new(), String::new());
        for (name, value, changed) in &facts {
            let is_new = self.tells.news == News::Update && self.changed.contains(changed);
            let mark = if is_new { " (new)" } else { "" };
            text += &format!("{name}{mark}: {value}\n");
            let value = match says.link.as_ref() == Some(value) {
                true => format!("<a href=\"{0}\">{0}</a>", escaped(value)),
                false => escaped(value).replace('\n', "<br>"),
            };
            let mark = if is_new { " <b>(new)</b>" } else { "" };
            rows += &row(name, &format!("{value}{mark}"));
        }
        if !self.is_cancelled() {
            text += &format!("Guests: {guests}\n");
            rows += &row("Guests", &escaped(&guests));
        }
        let ask = match self.is_cancelled() {
            true => "",
            false => {
                "Your email or calendar app may show buttons to accept or decline. You can also just reply to this email."
            }
        };
        let title = says.title();
        let begins = if words.is_empty() { String::new() } else { format!("{words}\n\n") };
        let text = format!("{begins}{did}\n\n{title}\n{text}\n{ask}").trim_end().to_owned();
        let words = match words {
            "" => String::new(),
            words => format!("<div style=\"margin:0 0 20px\">{}</div>", hub_format::to_page(words)),
        };
        let strike = if self.is_cancelled() { ";text-decoration:line-through" } else { "" };
        let page = format!(
            "<div style=\"max-width:560px\">{words}<div style=\"border:1px solid #8884;border-radius:12px;padding:20px 24px\">\
             <div style=\"color:#777;margin:0 0 6px\">{}</div>\
             <div style=\"font-size:22px;font-weight:600;line-height:1.3;margin:0 0 14px{strike}\">{}</div>\
             <table role=\"presentation\" cellpadding=\"0\" cellspacing=\"0\" style=\"line-height:1.45\">{rows}</table></div>{}</div>",
            escaped(&did),
            escaped(title),
            if ask.is_empty() { String::new() } else { format!("<p style=\"color:#777;font-size:13px\">{ask}</p>") },
        );
        (text, page)
    }
}

fn row(name: &str, value: &str) -> String {
    format!(
        "<tr><td style=\"color:#777;padding:4px 20px 4px 0;vertical-align:top;white-space:nowrap\">{name}</td>\
         <td style=\"padding:4px 0;vertical-align:top\">{value}</td></tr>"
    )
}

/// As other programs write it, so that people know it.
fn subject(news: News, title: &str) -> String {
    let word = match news {
        News::Invite => "Invitation",
        News::Update => "Updated invitation",
        News::Cancel => "Cancelled",
    };
    format!("{word}: {title}")
}

/// Whether an answer counts, and for whom.
fn judge(row: &AnswerRow, said: &Replied, hosted: Option<&HostedRow>, guests: &[GuestRow]) -> (Heard, Option<Uuid>) {
    let Some(hosted) = hosted else { return (Heard::Elsewhere, None) };
    // Anybody can write what they want into a file, so it has to come from the address that it is about.
    let is_theirs = row.is_trusted && row.sender.address.eq_ignore_ascii_case(&said.guest.address);
    let guest = guests.iter().find(|guest| guest.event == hosted.event && guest.is_at(&said.guest));
    let Some(guest) = guest.filter(|_| is_theirs) else { return (Heard::Unknown, None) };
    let heard = if row.occurrence != hosted.occurrence {
        Heard::Once
    } else if said.sequence < hosted.moved_in {
        Heard::Earlier
    } else {
        Heard::Yes
    };
    (heard, Some(guest.contact))
}

/// Which event an answer is about. Whoever is invited to all of something can answer for one time of it.
fn answered<'h>(row: &AnswerRow, hosted: &'h [HostedRow]) -> Option<&'h HostedRow> {
    let its = |occurrence: &str| hosted.iter().find(|one| one.uid == row.uid && one.occurrence == occurrence);
    its(&row.occurrence).or_else(|| its(""))
}

fn as_reply(answer: Answer) -> calendar::Reply {
    match answer {
        Answer::Yes => calendar::Reply::Yes,
        Answer::Maybe => calendar::Reply::Maybe,
        Answer::No => calendar::Reply::No,
    }
}

fn as_answer(reply: calendar::Reply) -> Option<Answer> {
    match reply {
        calendar::Reply::Waiting => None,
        calendar::Reply::Yes => Some(Answer::Yes),
        calendar::Reply::Maybe => Some(Answer::Maybe),
        calendar::Reply::No => Some(Answer::No),
    }
}

/// Keeps what somebody answers in a mail.
pub async fn keep_said(tx: &mut PgConnection, mailbox: Uuid, mail: Uuid, said: Option<&Said>) -> Result<()> {
    let Some(Said { file, says }) = said else { return Ok(()) };
    sqlx::query(
        "insert into guest_answers (mail, mailbox, uid, occurrence, file) values ($1, $2, $3, $4, $5)
         on conflict (mail) do nothing",
    )
    .bind(mail)
    .bind(mailbox)
    .bind(&says.uid)
    .bind(says.occurrence.as_deref().unwrap_or_default())
    .bind(file)
    .execute(tx)
    .await?;
    Ok(())
}

impl Store {
    async fn hosted(&self, events: &[Uuid]) -> Result<Vec<HostedRow>> {
        let query = format!("{HOSTED} where event = any($1)");
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(events).fetch_all(&self.pool).await?)
    }

    async fn hosted_as(&self, uids: &[&str]) -> Result<Vec<HostedRow>> {
        let query = format!("{HOSTED} where uid = any($1) and uid <> ''");
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(uids).fetch_all(&self.pool).await?)
    }

    /// Those that have guests who know of them, and that are not over yet as far as they know.
    async fn hosted_ahead(&self) -> Result<Vec<Uuid>> {
        let events = sqlx::query_scalar(
            "select event from hosted h where (ends_at is null or ends_at > now())
                 and exists (select from hosted_guests g where g.event = h.event)",
        );
        Ok(events.fetch_all(&self.pool).await?)
    }

    async fn invited_to(&self, events: &[Uuid]) -> Result<Vec<GuestRow>> {
        let guests = sqlx::query_as(
            "select event, contact, address, name, says, answer, words from hosted_guests where event = any($1)
             order by name, contact",
        );
        Ok(guests.bind(events).fetch_all(&self.pool).await?)
    }

    /// The mails about these events that have not gone out yet.
    async fn telling(&self, events: &[Uuid]) -> Result<Vec<TellingRow>> {
        let drafts = sqlx::query_as(
            "select id, tells as event, news, receivers from drafts
             where tells = any($1) and news is not null and gone_at is null and state in ('waiting', 'sending')",
        );
        Ok(drafts.bind(events).fetch_all(&self.pool).await?)
    }

    /// The person invites others to this from a mailbox.
    async fn hosts(&self, event: Uuid, mailbox: Uuid, link: Option<&str>) -> Result<()> {
        sqlx::query(
            "insert into hosted (event, mailbox, link) values ($1, $2, $3)
             on conflict (event) do update set mailbox = excluded.mailbox, link = coalesce(excluded.link, hosted.link)",
        )
        .bind(event)
        .bind(mailbox)
        .bind(link)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The guests need not hear how it is now.
    async fn leave_guests(&self, event: Uuid, says: &Says) -> Result<()> {
        sqlx::query("update hosted_guests set says = $2 where event = $1")
            .bind(event)
            .bind(Json(says))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// These have heard of how it is now.
    async fn have_heard(
        &self,
        telling: &Telling,
        name: &(String, String),
        ends_at: Option<Timestamp>,
        to: &[&EventGuest],
    ) -> Result<()> {
        let event = telling.tells.event;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "update hosted set uid = $2, occurrence = $3, moved_in = case when $5 then $4 else moved_in end,
                 sequence = $4, says = $6, ends_at = $7 where event = $1",
        )
        .bind(event)
        .bind(&name.0)
        .bind(&name.1)
        .bind(telling.sequence)
        .bind(telling.is_moved)
        .bind(Json(&telling.says))
        .bind(ends_at.map(|at| at.to_sqlx()))
        .execute(&mut *tx)
        .await?;
        for guest in to {
            let Some(party) = &guest.party else { continue };
            sqlx::query(
                // Whatever they said was about another time.
                "insert into hosted_guests (event, contact, address, name, says) values ($1, $2, $3, $4, $5)
                 on conflict (event, contact) do update set address = excluded.address, name = excluded.name,
                     says = excluded.says, answer = case when $6 then null else hosted_guests.answer end,
                     words = case when $6 then '' else hosted_guests.words end",
            )
            .bind(event)
            .bind(guest.contact)
            .bind(&party.address)
            .bind(&guest.name)
            .bind(Json(&telling.says))
            .bind(guest.news == Some(News::Invite) || telling.changed.contains(&Changed::Time))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// These do not come any more, and know it or need not. Whatever they hear later has to be newer than that.
    async fn uninvite(&self, event: Uuid, contacts: &[Uuid]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from hosted_guests where event = $1 and contact = any($2)")
            .bind(event)
            .bind(contacts)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "update hosted h set sequence = sequence + 2,
                 says = case when exists (select from hosted_guests g where g.event = h.event) then says end
             where event = $1",
        )
        .bind(event)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn guest_said(
        &self,
        event: Uuid,
        contact: Uuid,
        answer: Option<Answer>,
        words: &str,
        mail: Uuid,
    ) -> Result<bool> {
        // Mails can come in another order than they were written.
        let said = sqlx::query(
            "update hosted_guests set answer = $3, words = $4, answered_at = m.at from mails m
             where event = $1 and contact = $2 and m.id = $5 and (answered_at is null or answered_at <= m.at)",
        )
        .bind(event)
        .bind(contact)
        .bind(answer.map(word))
        .bind(words)
        .bind(mail)
        .execute(&self.pool)
        .await?;
        Ok(said.rows_affected() > 0)
    }

    async fn guest_answers(&self, what: &str, mails: &[Uuid]) -> Result<Vec<AnswerRow>> {
        let query =
            format!("{ANSWER} where {what} and ($1::uuid[] = '{{}}' or a.mail = any($1)) order by m.at limit $2");
        let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mails);
        Ok(query.bind(if mails.is_empty() { TOGETHER } else { i64::MAX }).fetch_all(&self.pool).await?)
    }

    /// Whoever else has invited the person to this by mail.
    async fn host_of(&self, uid: &str) -> Result<Option<String>> {
        let organizer: Option<(String, Json<Party>)> = sqlx::query_as(
            "select i.organizer, m.sender from invitations i join mails m on m.id = i.mail
             where i.uid = $1 and i.method = 'request' and not m.is_mine and i.organizer is not null
                 and i.organizer not in (select lower(address) from mailboxes) order by m.at desc limit 1",
        )
        .bind(uid)
        .fetch_optional(&self.pool)
        .await?;
        Ok(organizer.map(|(address, sender)| match sender.address.eq_ignore_ascii_case(&address) {
            true => sender.called().to_owned(),
            false => address,
        }))
    }
}

fn viewer(reader: Reader) -> Viewer {
    Viewer { user: reader.user, person: reader.person }
}

impl Mail {
    /// What the hub knows about these events, with what each is one time of.
    async fn about_events(&self, viewer: Viewer, store: &Store, events: &[Uuid]) -> Result<Vec<About>> {
        let calendars = &self.0.setup.calendars;
        let mut now = calendars.hosted(viewer, events).await?;
        let mut all = events.to_vec();
        let mut series: Vec<Uuid> = now.values().filter_map(|one| one.series).collect();
        series.retain(|one| !all.contains(one));
        series.sort_unstable();
        series.dedup();
        if !series.is_empty() {
            now.extend(calendars.hosted(viewer, &series).await?);
            // Those who come every time are first.
            all.splice(0..0, series);
        }
        let (rows, invited) = (store.hosted(&all).await?, store.invited_to(&all).await?);
        let telling = store.telling(&all).await?;
        let about = all.into_iter().map(|event| About {
            event,
            now: now.remove(&event),
            row: rows.iter().find(|row| row.event == event).cloned(),
            invited: invited.iter().filter(|guest| guest.event == event).cloned().collect(),
            telling: telling.iter().filter(|one| one.event == event).cloned().collect(),
        });
        Ok(about.collect())
    }

    /// Whoever invites people to an event instead of the person.
    async fn host(&self, viewer: Viewer, store: &Store, about: &[About]) -> Result<Option<String>> {
        for one in about {
            let Some(now) = &one.now else { continue };
            if !one.invited.is_empty() {
                continue;
            }
            let by = now.guests.iter().filter_map(|guest| guest.invited_by).find(|by| *by != viewer.person);
            if let Some(by) = by {
                let people = self.0.setup.calendars.people(viewer).await?;
                let name = people.into_iter().find(|person| person.id == by).map(|person| person.name);
                return Ok(Some(name.unwrap_or_else(|| "Someone else".into())));
            }
            if let Some(host) = store.host_of(&now.says.uid).await? {
                return Ok(Some(host));
            }
        }
        Ok(None)
    }

    async fn list(&self, viewer: Viewer, store: &Store, about: &[About]) -> Result<GuestList> {
        let (now, zone) = (Timestamp::now(), self.zone().await);
        let changed = together(about.iter().flat_map(|one| one.changed_for(|_| true)));
        let is_theirs = about.iter().all(|one| one.now.as_ref().is_none_or(|now| now.is_theirs));
        // What it is one time of comes before it.
        let says = about.last().and_then(About::says);
        let known = says.as_ref().or(about.last().and_then(About::known));
        Ok(GuestList {
            title: known.map(|says| says.title().to_owned()).unwrap_or_default(),
            when: says.as_ref().map(|says| says.next(now, &zone)),
            mailbox: about.iter().find_map(|one| Some(one.row.as_ref()?.mailbox)),
            host: self.host(viewer, store, about).await?,
            guests: about.iter().flat_map(About::guests).collect(),
            changed,
            is_over: !is_theirs || about.iter().all(|one| one.is_over(now, &zone)),
        })
    }

    /// Who comes to an event from outside the home, and what they know about it.
    pub async fn guest_list(&self, reader: Reader, event: Uuid) -> Result<GuestList> {
        if !self.is_used_by(reader.user) {
            return Err(MailError::NotFound);
        }
        let store = self.store(reader.user).await?;
        let about = self.about_events(viewer(reader), &store, &[event]).await?;
        if about.iter().all(|one| one.now.is_none() && one.row.is_none()) {
            return Err(MailError::NotFound);
        }
        self.list(viewer(reader), &store, &about).await
    }

    /// Every event whose guests know something that is not right any more, the soonest first.
    pub(crate) async fn outdated_guests(&self, reader: Reader) -> Result<Vec<Outdated>> {
        let store = self.store(reader.user).await?;
        let events = store.hosted_ahead().await?;
        if events.is_empty() {
            return Ok(vec![]);
        }
        let (now, zone) = (Timestamp::now(), self.zone().await);
        let mut found = vec![];
        for one in self.about_events(viewer(reader), &store, &events).await? {
            let event = one.event;
            let begins = one.says().as_ref().or(one.known()).map(|says| says.next(now, &zone).start());
            let list = self.list(viewer(reader), &store, &[one]).await?;
            if list.is_outdated() {
                found.push((begins, (event, list)));
            }
        }
        found.sort_by_key(|(begins, _)| *begins);
        Ok(found.into_iter().map(|(_, one)| one).collect())
    }

    /// Sends the guests of an event what they do not know yet, or remembers that they need not know.
    pub async fn tell_guests(&self, reader: Reader, event: Uuid, how: TellGuests) -> Result<GuestList> {
        if !self.is_used_by(reader.user) {
            return invalid("Connect a mailbox first");
        }
        let store = self.store(reader.user).await?;
        let about = self.about_events(viewer(reader), &store, &[event]).await?;
        let list = self.list(viewer(reader), &store, &about).await?;
        if let Some(host) = &list.host {
            return invalid(format!("{host} invites the guests to this event"));
        }
        if list.is_over {
            return invalid("This event is over, or you can't change it");
        }
        // The answers of those who are invited go where their invitation came from.
        let is_first = list.guests.iter().all(|guest| !guest.is_invited);
        let chosen = how.mailbox.filter(|_| is_first).or(list.mailbox);
        let mailbox = self.mailbox_for(reader, &store, chosen).await?;
        self.allow(reader, &store, &[mailbox.id], MailAccess::Send).await?;
        let mut drafts = vec![];
        for one in &about {
            if how.quietly {
                self.leave_as_is(viewer(reader), &store, one).await?;
                continue;
            }
            store.hosts(one.event, mailbox.id, how.link.as_deref()).await?;
            drafts.push(one.event);
        }
        // The link can be all that is new.
        for one in
            self.about_events(viewer(reader), &store, &drafts).await?.iter().filter(|one| drafts.contains(&one.event))
        {
            let Some(title) = one.says().as_ref().or(one.known()).map(|says| says.title().to_owned()) else { continue };
            let guests = one.guests();
            for news in [News::Cancel, News::Update, News::Invite] {
                let is_told = |guest: &&EventGuest| guest.news == Some(news) && !guest.is_on_its_way;
                let to: Vec<Party> = guests.iter().filter(is_told).filter_map(|guest| guest.party.clone()).collect();
                if to.is_empty() {
                    continue;
                }
                let content = DraftContent {
                    to,
                    subject: subject(news, &title),
                    text: how.words.trim().to_owned(),
                    signs: false,
                    tells: Some(Tells { event: one.event, news }),
                    ..DraftContent::new(mailbox.id)
                };
                let id = store.add_draft(&content, None, None).await?;
                if let Err(error) = self.send(reader, id, SendDraft::default()).await {
                    store.remove_draft(id).await?;
                    return Err(error);
                }
            }
        }
        self.guests_changed(reader);
        self.guest_list(reader, event).await
    }

    /// The one that the person has chosen, or their first. For the assistant, it is the first where it may send.
    async fn mailbox_for(&self, reader: Reader, store: &Store, chosen: Option<Uuid>) -> Result<MailboxRow> {
        if let Some(chosen) = chosen {
            return store.mailbox(chosen).await;
        }
        let mut all = store.mailboxes().await?;
        all.sort_by_key(|mailbox| reader.is_assistant && mailbox.access() < MailAccess::Send);
        all.into_iter().next().ok_or_else(|| MailError::Invalid("Connect a mailbox first".into()))
    }

    /// Nobody tells the guests what is different.
    async fn leave_as_is(&self, viewer: Viewer, store: &Store, about: &About) -> Result<()> {
        let gone: Vec<Uuid> =
            about.guests().iter().filter(|guest| guest.news == Some(News::Cancel)).map(|guest| guest.contact).collect();
        if !gone.is_empty() {
            store.uninvite(about.event, &gone).await?;
            self.note_reply(viewer, about.event, &gone, None, None).await?;
        }
        match about.says() {
            Some(says) => store.leave_guests(about.event, &says).await,
            None => Ok(()),
        }
    }

    /// Stops what has not gone out yet to the guests of an event.
    pub async fn stop_telling(&self, reader: Reader, event: Uuid) -> Result<GuestList> {
        let store = self.store(reader.user).await?;
        let about = self.about_events(viewer(reader), &store, &[event]).await?;
        let telling: Vec<&TellingRow> = about.iter().flat_map(|one| &one.telling).collect();
        if telling.is_empty() {
            return invalid("It's too late to undo. The email has been sent");
        }
        for one in telling {
            if !store.set_draft_state(one.id, &["waiting"], &DraftState::Writing).await? {
                return invalid("It's too late to undo. The email is being sent");
            }
            store.remove_draft(one.id).await?;
        }
        self.guests_changed(reader);
        self.guest_list(reader, event).await
    }

    fn guests_changed(&self, reader: Reader) {
        self.drafts_changed(reader.user);
        self.notices_changed(reader.user);
    }

    /// An event can be gone from the calendar by now, and then nobody has to know there who comes.
    async fn note_reply(
        &self,
        viewer: Viewer,
        event: Uuid,
        contacts: &[Uuid],
        reply: Option<calendar::Reply>,
        by: Option<Uuid>,
    ) -> Result<()> {
        match self.0.setup.calendars.note_reply(viewer, event, contacts, reply, by).await {
            Err(CalendarError::NotFound) => Ok(()),
            done => Ok(done?),
        }
    }

    /// What a mail to the guests of an event says at this moment. None if there is nothing to say any more.
    pub(crate) async fn what_to_tell(&self, viewer: Viewer, store: &Store, tells: Tells) -> Result<Option<Telling>> {
        let mut about = self.about_events(viewer, store, &[tells.event]).await?;
        about.retain(|one| one.event == tells.event);
        let Some(about) = about.pop() else { return Ok(None) };
        let Some(row) = &about.row else { return Ok(None) };
        let known = about.known().cloned();
        let mut guests = about.guests();
        let telling = match tells.news {
            News::Cancel => {
                guests.retain(|guest| guest.news == Some(News::Cancel));
                let Some(says) = known.filter(|_| !guests.is_empty()) else { return Ok(None) };
                Telling { tells, says, sequence: row.sequence + 1, is_moved: false, changed: vec![], guests }
            }
            News::Invite | News::Update => {
                guests.retain(|guest| guest.news != Some(News::Cancel));
                let Some(says) = about.says().filter(|_| !guests.is_empty()) else { return Ok(None) };
                let gets_it =
                    |contact| guests.iter().any(|guest| guest.contact == contact && guest.news == Some(tells.news));
                let changed = about.changed_for(gets_it);
                let is_other = known.as_ref().is_some_and(|known| *known != says);
                let is_moved = known.is_some_and(|known| says.changed(&known).contains(&Changed::Time));
                Telling { tells, says, sequence: row.sequence + i32::from(is_other), is_moved, changed, guests }
            }
        };
        Ok(Some(telling))
    }

    /// The mail is out, so a problem from here on is one of the hub.
    pub(crate) async fn has_told(
        &self,
        viewer: Viewer,
        store: &Store,
        row: &DraftRow,
        telling: &Telling,
        sent: &Content,
    ) {
        if let Err(error) = self.remember_told(viewer, store, row, telling, sent).await {
            tracing::error!("The hub does not know that the guests of an event have heard of it: {error}");
        }
    }

    async fn remember_told(
        &self,
        viewer: Viewer,
        store: &Store,
        row: &DraftRow,
        telling: &Telling,
        sent: &Content,
    ) -> Result<()> {
        let all: Vec<&Party> = row.receivers.iter().chain(&row.copied.0).chain(&row.hidden.0).collect();
        let has_heard = |guest: &&EventGuest| {
            let party = guest.party.as_ref();
            party.is_some_and(|party| all.iter().any(|to| to.address.eq_ignore_ascii_case(&party.address)))
        };
        let to: Vec<&EventGuest> = telling.guests.iter().filter(has_heard).collect();
        let contacts = |all: &mut dyn Iterator<Item = &&EventGuest>| all.map(|guest| guest.contact).collect::<Vec<_>>();
        let event = telling.tells.event;
        if telling.is_cancelled() {
            let gone = contacts(&mut to.iter());
            store.uninvite(event, &gone).await?;
            return self.note_reply(viewer, event, &gone, None, None).await;
        }
        let name = sent
            .invite
            .as_ref()
            .map(|invite| (invite.says.uid.clone(), invite.says.occurrence.clone().unwrap_or_default()));
        let name = name.unwrap_or_else(|| (telling.says.uid.clone(), String::new()));
        let ends_at = telling.says.ends_at(Timestamp::now(), &self.zone().await);
        // Whatever they said was about another time. That has to be gone before the list says that they know the new one, and
        // before the first of them answers.
        let is_moved = telling.changed.contains(&Changed::Time);
        let asked = contacts(&mut to.iter().filter(|guest| is_moved || !guest.is_invited));
        self.note_reply(viewer, event, &asked, Some(calendar::Reply::Waiting), Some(viewer.person)).await?;
        store.hosts(event, row.mailbox, None).await?;
        store.have_heard(telling, &name, ends_at, &to).await
    }

    /// What came in new mails from guests.
    pub(crate) async fn go_through_answers(&self, viewer: Viewer, store: &Store) -> Result<bool> {
        let new = store.guest_answers("a.is_new", &[]).await?;
        if new.is_empty() {
            return Ok(false);
        }
        let zone = self.zone().await;
        let uids: Vec<&str> = new.iter().map(|row| row.uid.as_str()).collect();
        let hosted = store.hosted_as(&uids).await?;
        let guests = store.invited_to(&hosted.iter().map(|one| one.event).collect::<Vec<_>>()).await?;
        for row in &new {
            if let (Some(said), Some(its)) = (row.says(&zone), answered(row, &hosted))
                && let (Heard::Yes, Some(contact)) = judge(row, &said, Some(its), &guests)
                // Whoever suggests another time has not said whether they come at this one.
                && let Some(answer) = said.answer.filter(|_| !said.suggests)
                && store.guest_said(its.event, contact, Some(answer), &said.words, row.mail).await?
            {
                let reply = Some(as_reply(answer));
                self.note_reply(viewer, its.event, &[contact], reply, Some(viewer.person)).await?;
            }
            sqlx::query("update guest_answers set is_new = false where mail = $1")
                .bind(row.mail)
                .execute(&store.pool)
                .await?;
        }
        Ok(true)
    }

    /// What guests say in these mails, as the person sees it.
    pub(crate) async fn guest_answers(&self, store: &Store, mails: &[Uuid]) -> Result<HashMap<Uuid, GuestAnswer>> {
        if mails.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = store.guest_answers("true", mails).await?;
        if rows.is_empty() {
            return Ok(HashMap::new());
        }
        let zone = self.zone().await;
        let uids: Vec<&str> = rows.iter().map(|row| row.uid.as_str()).collect();
        let hosted = store.hosted_as(&uids).await?;
        let guests = store.invited_to(&hosted.iter().map(|one| one.event).collect::<Vec<_>>()).await?;
        let shown = rows.iter().filter_map(|row| {
            let said = row.says(&zone)?;
            let its = answered(row, &hosted);
            let (heard, _) = judge(row, &said, its, &guests);
            let shown = GuestAnswer {
                guest: said.guest,
                answer: said.answer,
                words: said.words,
                title: said.title,
                when: hub_calendar::invited::on_clocks_of(&said.when, &zone),
                suggests: said.suggests,
                event: its.map(|its| its.event),
                heard,
            };
            Some((row.mail, shown))
        });
        Ok(shown.collect())
    }

    /// The events that the person invites others to by these names, with what their guests have said.
    pub(crate) async fn hosted_by_name(
        &self,
        store: &Store,
        uids: &[&str],
    ) -> Result<HashMap<(String, String), (Uuid, Vec<Guest>)>> {
        let hosted = store.hosted_as(uids).await?;
        let guests = store.invited_to(&hosted.iter().map(|one| one.event).collect::<Vec<_>>()).await?;
        let of = |event: Uuid| {
            let its = guests.iter().filter(|guest| guest.event == event);
            its.map(|guest| Guest { party: guest.party(), answer: guest.answer() }).collect()
        };
        Ok(hosted.into_iter().map(|one| ((one.uid, one.occurrence), (one.event, of(one.event)))).collect())
    }
}
