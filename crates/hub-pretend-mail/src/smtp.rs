use std::io;

use data_encoding::BASE64;
use jiff::Timestamp;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

use crate::{Office, Sent};

pub async fn talk(stream: TcpStream, office: Office) {
    let _ = serve(stream, office).await;
}

/// What is between `<` and `>`.
fn address(line: &str) -> String {
    let inside = line.split_once('<').and_then(|(_, rest)| rest.split_once('>'));
    inside.map(|(address, _)| address.to_lowercase()).unwrap_or_default()
}

async fn serve(stream: TcpStream, office: Office) -> io::Result<()> {
    let mut stream = BufReader::new(stream);
    stream.write_all(b"220 pretend.example ready\r\n").await?;
    let (mut me, mut from, mut to) = (None::<String>, String::new(), vec![]);
    let mut line = String::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let said = line.trim_end();
        let word = said.split([' ', ':']).next().unwrap_or_default().to_uppercase();
        let answer = match word.as_str() {
            "EHLO" => "250-pretend.example\r\n250-AUTH PLAIN XOAUTH2\r\n250 SIZE 30000000".to_owned(),
            "AUTH" => {
                let proof = said.rsplit(' ').next().and_then(|proof| BASE64.decode(proof.as_bytes()).ok());
                let proof = String::from_utf8_lossy(&proof.unwrap_or_default()).into_owned();
                let who = match said.to_uppercase().contains("XOAUTH2") {
                    true => proof.strip_prefix("user=").and_then(|rest| rest.split_once("\x01auth=Bearer ")),
                    false => proof.trim_start_matches('\0').split_once('\0'),
                };
                let who = who.map(|(name, key)| (name.to_owned(), key.trim_end_matches('\x01').to_owned()));
                let refuses = office.post().refuses.clone();
                match (who, refuses) {
                    // With a code of its own, or for good.
                    (_, Some(why)) if why.starts_with(|c: char| c.is_ascii_digit()) => why,
                    (_, Some(why)) => format!("535 5.7.139 {why}"),
                    (Some((name, key)), None) if office.lets_in(&name, &key) => {
                        me = Some(name);
                        "235 welcome".to_owned()
                    }
                    _ => "535 5.7.8 wrong name or password".into(),
                }
            }
            "MAIL" if me.is_none() => "530 5.7.0 sign in first".into(),
            "MAIL" if Some(address(said)) != me => "553 5.7.1 this is not you".into(),
            "MAIL" => {
                from = address(said);
                to.clear();
                "250 fine".into()
            }
            // To see what an app does then: some addresses do not work now, and others never.
            "RCPT" if address(said).starts_with("later@") => "451 4.3.0 Try again later".into(),
            "RCPT" if address(said).starts_with("nobody@") => "550 5.1.1 There is no such address".into(),
            "RCPT" => {
                to.push(address(said));
                "250 fine".into()
            }
            "DATA" => {
                stream.write_all(b"354 go on\r\n").await?;
                let mut raw = vec![];
                loop {
                    let mut line = vec![];
                    if stream.read_until(b'\n', &mut line).await? == 0 {
                        return Ok(());
                    }
                    if line == b".\r\n" {
                        break;
                    }
                    raw.extend_from_slice(line.strip_prefix(b".").unwrap_or(&line));
                }
                office.change(|post| {
                    for one in &to {
                        post.put(one, "INBOX", &raw, &[], Timestamp::now());
                    }
                    post.sent.push(Sent { from: from.clone(), to: to.clone(), raw });
                });
                "250 on its way".into()
            }
            "QUIT" => {
                stream.write_all(b"221 bye\r\n").await?;
                return Ok(());
            }
            "NOOP" | "RSET" => "250 fine".into(),
            _ => "502 what?".into(),
        };
        stream.write_all(format!("{answer}\r\n").as_bytes()).await?;
    }
}
