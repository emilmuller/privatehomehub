-- Programs that the AI wrote, as pages and as parts of other pages.
create table screens (
    -- Every change is a new row, so an earlier version can always be brought back. The newest row of a screen counts.
    id           uuid primary key default uuidv7(),
    screen       uuid not null,
    name         text not null,
    icon         text not null default 'layout-grid',
    about        text not null default '',
    code         text not null,
    why          text not null default '',
    removed      boolean not null default false,
    created_at   timestamptz not null default now(),
    -- What the program is for, see brings.rs. The hub finds out when it tries it.
    brings       jsonb,
    -- What is wrong with this version, once it turned out not to work. The hub never goes back to such a one.
    broken       text,
    -- The person who wanted it. Nobody if the hub did it.
    made_by      uuid,
    by_assistant boolean not null default false,
    -- The version that this one is again, after somebody went back to it. A removed one is a copy of the first version if
    -- everything is undone.
    copy_of      uuid,
    -- Whether it came with the hub. An update puts a better version in the place of such a one, until somebody changes it.
    from_hub     boolean not null default false
);
create index screens_screen_idx on screens (screen, id desc);

comment on table screens is
    'Screens the AI made, which appear in all apps. Use the tools for screens to change them, they check the code and keep earlier versions.';

create table customizations (
    id           uuid primary key default uuidv7(),
    changes      jsonb not null check (jsonb_typeof(changes) = 'object'),
    why          text not null default '',
    made_by      uuid,
    by_assistant boolean not null default false,
    created_at   timestamptz not null default now(),
    undone_at    timestamptz
);

comment on table customizations is
    'What was changed about the pages of the app: in another order, hidden or renamed. The apps show the result of all of them, from the oldest to the newest. Use the deeds app.pages, app.change and app.undo instead of writing here.';
comment on column customizations.undone_at is 'Set if somebody has undone it. Then it does not count.';
