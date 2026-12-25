-- How somebody who lives here wants to have a chat: pinned, or without notifications.
create table chat_options (
    chat    uuid not null references chats on delete cascade,
    account uuid not null,
    options jsonb not null,
    primary key (chat, account)
);
create index on chat_options (account);
