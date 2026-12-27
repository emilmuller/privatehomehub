use std::{collections::BTreeSet, io, time::Duration};

use data_encoding::BASE64;
use jiff::{Timestamp, tz::TimeZone};
use mail_parser::MessageParser;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

use crate::{Folder, Letter, Office, Post};

pub async fn talk(stream: TcpStream, office: Office) {
    let talk = Talk { stream: BufReader::new(stream), office, me: String::new(), open: None, heard: (0, None) };
    let _ = talk.serve().await;
}

struct Talk {
    stream: BufReader<TcpStream>,
    office: Office,
    me: String,
    /// The folder that is open.
    open: Option<String>,
    /// How many letters were in it and its newest state, as far as they have heard.
    heard: (usize, Option<u64>),
}

/// Takes a command apart. Lists in parentheses stay whole.
fn words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut depth, mut is_quoted, mut has_word) = (vec![], String::new(), 0, false, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if is_quoted => word.extend(chars.next()),
            '"' if depth == 0 => (is_quoted, has_word) = (!is_quoted, true),
            ' ' if depth == 0 && !is_quoted => {
                if has_word {
                    words.push(std::mem::take(&mut word));
                }
                has_word = false;
            }
            _ => {
                match c {
                    '(' | '[' if !is_quoted => depth += 1,
                    ')' | ']' if !is_quoted => depth -= 1,
                    _ => {}
                }
                word.push(c);
                has_word = true;
            }
        }
    }
    if has_word {
        words.push(word);
    }
    words
}

fn is_in(set: &str, uid: u32, last: u32) -> bool {
    let number = |text: &str| if text == "*" { last } else { text.parse().unwrap_or(0) };
    set.split(',').any(|part| match part.split_once(':') {
        Some((from, to)) => {
            let (from, to) = (number(from), number(to));
            (from.min(to)..=from.max(to)).contains(&uid)
        }
        None => number(part) == uid,
    })
}

fn header(raw: &[u8]) -> &[u8] {
    let end = raw.windows(4).position(|four| four == b"\r\n\r\n").map_or(raw.len(), |at| at + 4);
    &raw[..end]
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The parts of a mail, all on one level.
fn structure(raw: &[u8]) -> String {
    let Some(mail) = MessageParser::default().parse(raw) else {
        return "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 0 0)".into();
    };
    let mut parts = String::from("(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"8BIT\" 10 1 NIL NIL NIL NIL)");
    for file in mail.attachments() {
        let kind = file.content_type();
        let (main, sub) = kind.map_or(("application".into(), "octet-stream".into()), |kind| {
            (kind.ctype().to_owned(), kind.subtype().unwrap_or("octet-stream").to_owned())
        });
        let name = quoted(file.attachment_name().unwrap_or("file"));
        parts += &format!(
            "({} {} (\"NAME\" {name}) NIL NIL \"BASE64\" {} NIL (\"ATTACHMENT\" (\"FILENAME\" {name})) NIL NIL)",
            quoted(&main),
            quoted(&sub),
            file.decoded().len() * 100 / 73
        );
    }
    format!("({parts} \"MIXED\" (\"BOUNDARY\" \"x\") NIL NIL NIL)")
}

/// The answer to `FETCH` for one mail.
fn shown(letter: &Letter, number: usize, wants: &str) -> Vec<u8> {
    let mut parts: Vec<Vec<u8>> = vec![format!("UID {}", letter.uid).into_bytes()];
    let upper = wants.to_uppercase();
    if upper.contains("FLAGS") {
        parts.push(format!("FLAGS ({})", letter.flags.iter().cloned().collect::<Vec<_>>().join(" ")).into_bytes());
    }
    if upper.contains("INTERNALDATE") {
        let came = TimeZone::UTC.to_datetime(letter.came).strftime("%d-%b-%Y %H:%M:%S +0000").to_string();
        parts.push(format!("INTERNALDATE \"{came}\"").into_bytes());
    }
    if upper.contains("RFC822.SIZE") {
        parts.push(format!("RFC822.SIZE {}", letter.raw.len()).into_bytes());
    }
    if upper.contains("BODYSTRUCTURE") {
        parts.push(format!("BODYSTRUCTURE {}", structure(&letter.raw)).into_bytes());
    }
    let mut literal = |name: &str, bytes: &[u8]| {
        parts.push([format!("{name} {{{}}}\r\n", bytes.len()).as_bytes(), bytes].concat());
    };
    if upper.contains("HEADER.FIELDS (MESSAGE-ID)") {
        let head = String::from_utf8_lossy(header(&letter.raw)).into_owned();
        let line = head.lines().find(|line| line.to_lowercase().starts_with("message-id:"));
        let line = line.map(|line| format!("{line}\r\n")).unwrap_or_default();
        literal("BODY[HEADER.FIELDS (MESSAGE-ID)]", format!("{line}\r\n").as_bytes());
    } else if let Some((_, rest)) = upper.split_once("BODY.PEEK[]") {
        let part = rest.strip_prefix("<0.").and_then(|rest| rest.split('>').next()?.parse::<usize>().ok());
        match part {
            Some(length) => literal("BODY[]<0>", &letter.raw[..length.min(letter.raw.len())]),
            None => literal("BODY[]", &letter.raw),
        }
    }
    [format!("* {number} FETCH (").as_bytes(), &parts.join(&b' '), b")\r\n"].concat()
}

impl Talk {
    async fn say(&mut self, what: impl AsRef<[u8]>) -> io::Result<()> {
        self.stream.write_all(what.as_ref()).await
    }

    /// A command, with what comes after its first line. `None` once they hang up.
    async fn hear(&mut self) -> io::Result<Option<(String, Option<Vec<u8>>)>> {
        let mut line = String::new();
        if self.stream.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        let line = line.trim_end().to_owned();
        let size = line.strip_suffix('}').and_then(|line| line.rsplit_once('{')?.1.parse::<usize>().ok());
        let Some(size) = size else { return Ok(Some((line, None))) };
        self.say("+ go on\r\n").await?;
        let mut literal = vec![0; size];
        self.stream.read_exact(&mut literal).await?;
        let mut rest = String::new();
        self.stream.read_line(&mut rest).await?;
        Ok(Some((line, Some(literal))))
    }

    fn folder<T>(&self, name: &str, look: impl FnOnce(&Folder) -> T) -> Option<T> {
        self.office.post().mailboxes.get(&self.me)?.folders.get(name).map(look)
    }

    fn now(&self) -> (usize, Option<u64>) {
        let look = |folder: &Folder| (folder.letters.len(), folder.letters.iter().map(|letter| letter.state).max());
        self.open.as_ref().and_then(|open| self.folder(open, look)).unwrap_or_default()
    }

    fn change<T>(&self, name: &str, change: impl FnOnce(&mut Folder, u64) -> T) -> Option<T> {
        self.office.change(|post: &mut Post| {
            post.state += 1;
            let state = post.state;
            post.mailboxes.get_mut(&self.me)?.folders.get_mut(name).map(|folder| change(folder, state))
        })
    }

    async fn serve(mut self) -> io::Result<()> {
        self.say("* OK pretend.example ready\r\n").await?;
        while let Some((line, literal)) = self.hear().await? {
            let words = words(&line);
            let [tag, command, rest @ ..] = words.as_slice() else { continue };
            let command = command.to_uppercase();
            let is_free = ["CAPABILITY", "LOGIN", "AUTHENTICATE", "LOGOUT"].contains(&command.as_str());
            let answer = match command.as_str() {
                _ if self.me.is_empty() && !is_free => "NO sign in first".to_owned(),
                "UID" => self.with_numbers(rest).await?,
                _ => self.answer(tag, &command, rest, literal).await?,
            };
            self.say(format!("{tag} {answer}\r\n")).await?;
            if command == "LOGOUT" {
                break;
            }
        }
        Ok(())
    }

    async fn answer(
        &mut self,
        tag: &str,
        command: &str,
        rest: &[String],
        literal: Option<Vec<u8>>,
    ) -> io::Result<String> {
        let word = |at: usize| rest.get(at).cloned().unwrap_or_default();
        let done = "OK done".to_owned();
        Ok(match command {
            "CAPABILITY" => {
                let skills = self.office.skills;
                let mut can = "IMAP4rev1 AUTH=XOAUTH2".to_owned();
                for (has, name) in [
                    (skills.idle, "IDLE"),
                    (skills.moves, "MOVE"),
                    (skills.counts, "CONDSTORE"),
                    (skills.expunges_some, "UIDPLUS"),
                    (skills.marks, "SPECIAL-USE"),
                ] {
                    if has {
                        can += &format!(" {name}");
                    }
                }
                self.say(format!("* CAPABILITY {can}\r\n")).await?;
                done
            }
            "LOGIN" => match self.office.lets_in(&word(0), &word(1)) {
                true => {
                    self.me = word(0);
                    done
                }
                false => "NO [AUTHENTICATIONFAILED] Invalid credentials".into(),
            },
            "AUTHENTICATE" => {
                self.say("+ \r\n").await?;
                let mut proof = String::new();
                self.stream.read_line(&mut proof).await?;
                let proof = BASE64.decode(proof.trim().as_bytes()).unwrap_or_default();
                let proof = String::from_utf8_lossy(&proof).into_owned();
                let who = proof.strip_prefix("user=").and_then(|rest| rest.split_once("\x01auth=Bearer "));
                match who.filter(|(name, key)| self.office.lets_in(name, key.trim_end_matches('\x01'))) {
                    Some((name, _)) => {
                        self.me = name.to_owned();
                        done
                    }
                    None => {
                        self.say("+ eyJzdGF0dXMiOiI0MDAifQ==\r\n").await?;
                        self.stream.read_line(&mut String::new()).await?;
                        "NO [AUTHENTICATIONFAILED] Invalid credentials".into()
                    }
                }
            }
            "LIST" => {
                let marks = self.office.skills.marks;
                let folders: Vec<_> = {
                    let post = self.office.post();
                    let folders = post.mailboxes.get(&self.me).map(|mailbox| &mailbox.folders);
                    folders.into_iter().flatten().map(|(name, folder)| (name.clone(), folder.mark.clone())).collect()
                };
                for (name, mark) in folders {
                    let mark = mark.filter(|_| marks).unwrap_or("\\HasNoChildren".into());
                    self.say(format!("* LIST ({mark}) \"/\" {}\r\n", quoted(&name))).await?;
                }
                done
            }
            "SELECT" | "STATUS" => {
                let counts = self.office.skills.counts;
                let about = self.folder(&word(0), |folder| {
                    let state = folder.letters.iter().map(|letter| letter.state).max().unwrap_or(1);
                    (folder.letters.len(), folder.validity, folder.next_uid, state)
                });
                let Some((there, validity, next, state)) = about else {
                    return Ok("NO there is no such folder".into());
                };
                if command == "STATUS" {
                    self.say(format!("* STATUS {} (MESSAGES {there} UIDNEXT {next})\r\n", quoted(&word(0)))).await?;
                    return Ok(done);
                }
                self.open = Some(word(0));
                self.heard = self.now();
                self.say(format!(
                    "* {there} EXISTS\r\n* 0 RECENT\r\n* FLAGS (\\Seen \\Flagged \\Deleted)\r\n\
                     * OK [UIDVALIDITY {validity}] fine\r\n* OK [UIDNEXT {next}] fine\r\n"
                ))
                .await?;
                if counts {
                    self.say(format!("* OK [HIGHESTMODSEQ {state}] fine\r\n")).await?;
                }
                "OK [READ-WRITE] done".into()
            }
            "CREATE" => {
                self.office.change(|post| post.add_folder(&self.me, &word(0), None));
                done
            }
            "RENAME" | "DELETE" => {
                let is_done = self.office.change(|post| {
                    let folders = &mut post.mailboxes.get_mut(&self.me)?.folders;
                    let folder = folders.remove(&word(0))?;
                    if command == "RENAME" {
                        folders.insert(word(1), folder);
                    }
                    Some(())
                });
                if is_done.is_some() { done } else { "NO there is no such folder".into() }
            }
            "APPEND" => {
                let flags: Vec<String> = word(1)
                    .trim_matches(['(', ')'])
                    .split(' ')
                    .filter(|flag| flag.starts_with('\\'))
                    .map(str::to_owned)
                    .collect();
                let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
                let raw = literal.unwrap_or_default();
                let put = self.office.change(|post| post.put(&self.me, &word(0), &raw, &flags, Timestamp::now()));
                if put.is_some() { done } else { "NO [TRYCREATE] there is no such folder".into() }
            }
            "IDLE" => return self.idle(tag).await,
            "EXPUNGE" => {
                let open = self.open.clone().unwrap_or_default();
                self.office.change(|post| post.take_out(&self.me, &open, true, |letter| letter.is("\\Deleted")));
                done
            }
            "SUBSCRIBE" | "NOOP" | "CLOSE" => done,
            "LOGOUT" => {
                self.say("* BYE\r\n").await?;
                done
            }
            _ => "BAD what?".into(),
        })
    }

    async fn idle(&mut self, _: &str) -> io::Result<String> {
        let mut news = self.office.news.subscribe();
        // What happened since they opened the folder is news as well.
        news.mark_changed();
        self.say("+ idling\r\n").await?;
        let mut line = String::new();
        loop {
            tokio::select! {
                heard = self.stream.read_line(&mut line) => {
                    heard?;
                    return Ok(if line.trim().eq_ignore_ascii_case("DONE") { "OK done".into() } else { "BAD what?".into() });
                }
                _ = news.changed() => {
                    // What is written together comes together.
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    let ((before, state), (now, state_now)) = (self.heard, self.now());
                    if now < before {
                        self.say("* 1 EXPUNGE\r\n").await?;
                    } else if now > before {
                        self.say(format!("* {now} EXISTS\r\n")).await?;
                    } else if state != state_now {
                        self.say("* 1 FETCH (FLAGS ())\r\n").await?;
                    }
                    self.heard = (now, state_now);
                }
            }
        }
    }

    async fn with_numbers(&mut self, words: &[String]) -> io::Result<String> {
        let word = |at: usize| words.get(at).cloned().unwrap_or_default();
        let Some(open) = self.open.clone() else { return Ok("BAD open a folder first".into()) };
        let set = word(1);
        let last = self.folder(&open, |folder| folder.next_uid.saturating_sub(1)).unwrap_or_default();
        let done = "OK done".to_owned();
        Ok(match word(0).to_uppercase().as_str() {
            "SEARCH" => {
                let ask = words[1..].join(" ");
                let id = ask.strip_prefix("HEADER Message-ID ").map(str::to_owned);
                let marks: Vec<(&str, bool)> = ask
                    .split(' ')
                    .filter_map(|word| match word {
                        "DELETED" => Some(("\\Deleted", true)),
                        "UNDELETED" => Some(("\\Deleted", false)),
                        "UNDRAFT" => Some(("\\Draft", false)),
                        _ => None,
                    })
                    .collect();
                let found = self.folder(&open, |folder| {
                    let fits = |letter: &&Letter| {
                        if marks.iter().any(|(flag, on)| letter.is(flag) != *on) {
                            return false;
                        }
                        let head = String::from_utf8_lossy(header(&letter.raw)).to_lowercase();
                        let line = head.lines().find(|line| line.starts_with("message-id:")).unwrap_or_default();
                        id.as_ref().is_none_or(|id| line.contains(&id.to_lowercase()))
                    };
                    folder.letters.iter().filter(fits).map(|letter| format!(" {}", letter.uid)).collect::<String>()
                });
                self.say(format!("* SEARCH{}\r\n", found.unwrap_or_default())).await?;
                done
            }
            "FETCH" => {
                let wants = words[2..].join(" ");
                let since = wants
                    .split_once("CHANGEDSINCE ")
                    .and_then(|(_, rest)| rest.trim_end_matches(')').parse::<u64>().ok());
                let shown: Vec<Vec<u8>> = self
                    .folder(&open, |folder| {
                        let all = folder.letters.iter().enumerate();
                        all.filter(|(_, letter)| is_in(&set, letter.uid, last))
                            .filter(|(_, letter)| since.is_none_or(|since| letter.state > since))
                            .map(|(at, letter)| shown(letter, at + 1, &wants))
                            .collect()
                    })
                    .unwrap_or_default();
                for one in shown {
                    self.say(one).await?;
                }
                done
            }
            "STORE" => {
                let (how, flags) = (word(2), word(3));
                let flags: BTreeSet<String> = flags.trim_matches(['(', ')']).split(' ').map(str::to_owned).collect();
                self.change(&open, |folder, state| {
                    for letter in folder.letters.iter_mut().filter(|letter| is_in(&set, letter.uid, last)) {
                        match how.starts_with('+') {
                            true => letter.flags.extend(flags.iter().cloned()),
                            false => letter.flags.retain(|flag| !flags.contains(flag)),
                        }
                        letter.state = state;
                    }
                });
                done
            }
            command @ ("MOVE" | "COPY") => {
                let to = word(2);
                if self.folder(&to, |_| ()).is_none() {
                    return Ok("NO [TRYCREATE] there is no such folder".into());
                }
                let letters = self.folder(&open, |folder| {
                    folder.letters.iter().filter(|letter| is_in(&set, letter.uid, last)).cloned().collect::<Vec<_>>()
                });
                self.office.change(|post| {
                    for letter in letters.unwrap_or_default() {
                        let flags: Vec<&str> = letter.flags.iter().map(String::as_str).collect();
                        post.put(&self.me, &to, &letter.raw, &flags, letter.came);
                    }
                });
                if command == "MOVE" {
                    self.change(&open, |folder, _| folder.letters.retain(|letter| !is_in(&set, letter.uid, last)));
                }
                done
            }
            "EXPUNGE" => {
                let goes = |letter: &Letter| letter.is("\\Deleted") && is_in(&set, letter.uid, last);
                self.office.change(|post| post.take_out(&self.me, &open, true, goes));
                done
            }
            _ => "BAD what?".into(),
        })
    }
}
