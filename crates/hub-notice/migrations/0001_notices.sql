-- What this person did with what the hub noticed for them. The notices themselves are never kept: every part of the hub
-- works them out again whenever somebody looks. The AI may have been here first, so nothing is assumed to be missing.

create table if not exists notices (
    id           text primary key,
    kind         text not null,
    title        text not null,
    waved_off_at timestamptz,
    pressed_at   timestamptz
);
create index if not exists notices_kind on notices (kind);

comment on table notices is
    'What the hub pointed out to this person in their overview of the day, and what they did with it. Only those they did something with are in here. It tells what is worth pointing out: a kind that they always wave off is not.';
comment on column notices.kind is 'What sort of thing it was, such as day:nobody-free. The part of the hub that noticed it comes first.';
comment on column notices.waved_off_at is 'When they said that they did not want to see it.';
comment on column notices.pressed_at is 'When they used one of its buttons, so it was of use.';

create table if not exists notice_kinds (
    kind    text primary key,
    wanted  boolean not null default true,
    example text not null default ''
);

comment on table notice_kinds is 'Sorts of notices that this person said they want or do not want to hear of. Only they decide that.';
comment on column notice_kinds.example is 'The title of the one that made them say so.';
