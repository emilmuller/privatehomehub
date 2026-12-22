-- What the AI has to know about each chat it is in. What was said there is in its own books.
create table ai_rooms (
    chat   uuid primary key,
    -- Stands for what the AI remembers of the chat.
    memory uuid not null,
    -- Who may know what it remembers.
    people uuid[] not null,
    -- The number of the newest letter it has listened to.
    heard  bigint not null
);
