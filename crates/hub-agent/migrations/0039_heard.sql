-- What somebody at home has written that an idea is about, such as a note on the wall. It is shown there, too.
alter table ideas
    add about jsonb,
    -- What the AI said when it was done with what they said yes to. Empty if it had nothing to say.
    add result text;
create index on ideas (about) where about is not null;
