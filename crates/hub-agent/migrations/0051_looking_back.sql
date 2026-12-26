-- When something went wrong in a conversation, the AI looks back at it a while later and notes what it learned.
alter table conversations
    -- Up to which entry it was seen whether there is something to learn from.
    add column seen_back_to uuid,
    -- The conversation that this one looks back at. It goes with it.
    add column looks_back_at uuid references conversations on delete cascade;
create index on conversations (looks_back_at) where looks_back_at is not null;

-- What was before this is the business of whoever puts the wiki in order.
update conversations set seen_back_to = head_id;
