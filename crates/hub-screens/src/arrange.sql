create table if not exists customizations (
    id           uuid primary key default uuidv7(),
    changes      jsonb not null check (jsonb_typeof(changes) = 'object'),
    why          text not null default '',
    made_by      uuid,
    by_assistant boolean not null default false,
    created_at   timestamptz not null default now(),
    undone_at    timestamptz
);

comment on table customizations is
    'What was changed about the pages of the app: pinned to Home, hidden or renamed. The apps show the result of all of them, from the oldest to the newest. Use the deeds app.pages, app.change and app.undo instead of writing here.';
comment on column customizations.undone_at is 'Set if somebody has undone it. Then it does not count.';

-- What people had pinned before pins were a change like any other.
do $$
begin
    if exists (
        select from information_schema.columns
        where table_schema = current_schema() and table_name = 'dock' and column_name = 'places'
    ) then
        insert into customizations (changes, why)
        select
            jsonb_build_object(
                'pages', coalesce((
                    select jsonb_object_agg(key, jsonb_build_object('pinned', key = any (places)))
                    from unnest(places || '{messages,calendar,photos,files,posts,assistant}'::text[]) key
                ), '{}'),
                'order', to_jsonb(places)
            ),
            'Pinned before'
        from dock;
        drop table dock;
    end if;
end $$;
