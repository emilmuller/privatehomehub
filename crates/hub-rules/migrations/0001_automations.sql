-- What the house does automatically. Each file is a program in TypeScript, see packages/home.
create table house_automations (
    -- Every change is a new row, so an earlier version can always be brought back. The newest row of an automation counts.
    id           uuid primary key default uuidv7(),
    automation   uuid not null,
    -- What other files call it, and what its devices are known by in the smart home. It never changes.
    file         text not null,
    name         text not null,
    about        text not null default '',
    code         text not null,
    why          text not null default '',
    is_on        boolean not null default true,
    removed      boolean not null default false,
    created_at   timestamptz not null default now(),
    -- The person who wanted it. Nobody if the hub did it.
    made_by      uuid,
    by_assistant boolean not null default false,
    -- The version that this one is again, after somebody went back to it.
    copy_of      uuid
);
create index house_automations_automation_idx on house_automations (automation, id desc);

comment on table house_automations is
    'What the house does automatically: rules, virtual devices and values in TypeScript, with all earlier versions. Use the tools for automations to change them, they check the code and keep earlier versions.';
