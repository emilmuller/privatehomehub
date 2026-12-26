-- The AI may have made a table with this name, so every column is added on its own.
create table if not exists screens (
    id uuid primary key default uuidv7()
);
-- Every change is a new row, so an earlier version can always be brought back. The newest row of a screen counts.
alter table screens add column if not exists screen uuid;
alter table screens add column if not exists name text not null default '';
alter table screens add column if not exists icon text not null default 'layout-grid';
alter table screens add column if not exists about text not null default '';
alter table screens add column if not exists code text not null default '';
alter table screens add column if not exists why text not null default '';
alter table screens add column if not exists removed boolean not null default false;
alter table screens add column if not exists created_at timestamptz not null default now();
-- What the program is for, see brings.rs. The hub finds out when it tries it.
alter table screens add column if not exists brings jsonb;
-- What is wrong with this version, once it turned out not to work. The hub never goes back to such a one.
alter table screens add column if not exists broken text;
-- The person who wanted it. Nobody if the hub did it.
alter table screens add column if not exists made_by uuid;
alter table screens add column if not exists by_assistant boolean not null default false;
-- The version that this one is again, after somebody went back to it. A removed one is a copy of the first version if
-- everything is undone.
alter table screens add column if not exists copy_of uuid;
-- Whether it came with the hub. An update puts a better version in the place of such a one, until somebody changes it.
alter table screens add column if not exists from_hub boolean;
alter table screens alter column from_hub set default false;
-- Only the reason said so before, and that was worded differently once.
update screens set from_hub = true, why = 'Included from the start'
    where from_hub is null and why in ('Included from the start', 'Included with every home', 'It is there from the beginning', 'Every home begins with it');
update screens set from_hub = true, why = 'Replaced by the version from a hub update'
    where from_hub is null and why in ('Replaced by the version from a hub update', 'A newer hub came with a better one');
update screens set from_hub = false where from_hub is null;
create index if not exists screens_screen_idx on screens (screen, id desc);

comment on table screens is
    'Screens the AI made, which appear in all apps. Use the tools for screens to change them, they check the code and keep earlier versions.';
