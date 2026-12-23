create table if not exists offered_calendars (
    provider text primary key,
    offered_at timestamptz not null default now()
);

comment on table offered_calendars is
    'Which calendars already appeared by themselves, such as the one for the chores. One that somebody deletes stays away because of this.';
