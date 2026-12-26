-- Which model the people in a chat want the AI to use there, and what it has told them about its models. Not a part of
-- ai_rooms, because that begins anew whenever somebody joins.
create table ai_wishes (
    chat uuid primary key,
    wish jsonb not null
);
