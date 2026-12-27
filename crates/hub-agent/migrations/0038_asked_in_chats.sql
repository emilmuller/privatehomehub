-- What somebody in the chat has to do because of a message, as the hub understood it. The task itself is on their own list,
-- with the same id. What they have made of it since is not here, because the others in the chat may not know that.
create table asked_in_chats (
    id       uuid primary key,
    message  uuid not null,
    account  uuid not null,
    person   uuid not null,
    -- One message can ask for several things.
    place    integer not null,
    name     text not null,
    due      date,
    -- Somebody has said in the chat that it is done.
    is_over  boolean not null default false,
    found_at timestamptz not null default now(),
    unique (message, account, place)
);
