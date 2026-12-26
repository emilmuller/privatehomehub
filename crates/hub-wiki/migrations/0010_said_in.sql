-- People also say something in posts and notes, so there are three places by now: `assistant`, `chat` and `post`. The talk is
-- the post then, and the message is the post or the comment.
alter table sources add column said_in text not null default 'assistant';
update sources set said_in = 'chat' where is_chat;
alter table sources drop column is_chat;
