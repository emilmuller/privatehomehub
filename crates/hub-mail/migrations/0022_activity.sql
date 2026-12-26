-- What was done to conversations is a part of Activity as well.
alter table deeds
    -- The change there that it belongs to. Nothing for what Activity has from somewhere else, such as from the assistant.
    add column change uuid,
    -- For each thing that was done, what undoes it and what does it again. See `Turn` in the code.
    add column turns jsonb,
    add column undone_at timestamptz,
    -- What a model was asked for, which is a line in Activity already.
    add column line text,
    -- Activity has not heard of it yet.
    add column is_new boolean not null default false;
create index on deeds (change, id) where change is not null;
create index on deeds (id) where is_new;
