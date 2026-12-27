-- Who cannot do what they usually do, and when. It all comes from the calendar, so that there is one place to say it, and
-- everything that has to know it only has to look here.
create table absences (
    id        uuid primary key default uuidv7(),
    event     uuid not null,
    original  timestamp,
    person    uuid,
    kind      text not null check (kind in ('away', 'unwell')),
    title     text not null,
    starts_on date not null,
    back_on   date not null check (back_on > starts_on),
    counts    boolean not null default true,
    unique nulls not distinct (event, original, person)
);
create index absences_days on absences (back_on, starts_on);

comment on table absences is
    'Who is away from home or ill, and when. The hub fills it from the events in the calendar and overwrites what you change, except for counts. So when somebody says that they are going away, are ill or are staying with someone, add an event with the people it is about, and it is here a moment later. The page To-do pauses what has to wait until then and passes on turns by itself, so do not change tasks for it. In home it only has what everyone at home can see. What only one person can see is in their own database, for that person alone.';
comment on column absences.event is 'The event that says so.';
comment on column absences.original is 'Which time of it this is, if the event repeats.';
comment on column absences.person is 'Who it is. A row without a person says that nobody is at home during these days.';
comment on column absences.kind is 'away: not at home, day and night. unwell: ill or injured, so somebody else has to do what they usually do.';
comment on column absences.starts_on is 'The first day on which they do nothing at home.';
comment on column absences.back_on is 'The first day on which they can do something again.';
comment on column absences.counts is
    'False if somebody said that everything goes on as usual anyway. Set it for all rows of the event. Everything that uses this table leaves out these rows.';
