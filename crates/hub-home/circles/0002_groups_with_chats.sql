alter table circles
    -- When somebody last gave it another name or other people. The devices of those who are in it compare it with what its
    -- chat says, so it only ever goes up.
    add changed_at timestamptz not null default now(),
    add changed_by uuid,
    -- Whose app starts the chat of the group, if it was made without one. A person like those in it.
    add chat_by uuid,
    -- Nobody sees it any more, and after 30 days everything in it goes for good.
    add deleted_at timestamptz,
    add deleted_by uuid,
    add check ((deleted_at is null) = (deleted_by is null));

-- Groups from before they had chats get one.
update circles set chat_by = (select person_id from circle_people where circle_id = id order by person_id limit 1)
where name is not null;
