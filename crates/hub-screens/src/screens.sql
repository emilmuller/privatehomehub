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
create index if not exists screens_screen_idx on screens (screen, id desc);

comment on table screens is
    'Screens the AI made, which appear in all apps. Use the tools for screens to change them, they check the code and keep earlier versions.';
