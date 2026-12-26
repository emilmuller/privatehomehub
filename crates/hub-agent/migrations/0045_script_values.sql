-- What the scripts of a conversation have kept for the next ones, as an object in JSON. As text, because jsonb refuses some
-- characters that JavaScript allows.
create table script_values (
    conversation_id uuid primary key references conversations on delete cascade,
    value text not null
);
