-- How this person signs in on a website, so that the hub does the same steps the next time. Encrypted like everything that
-- the browser remembers, because it says who they are. Never a password or a code.
alter table websites add column way_in bytea;
-- Which AI reads the pages there. Empty for the one that they always use.
alter table websites add column reader text;
-- Which conversations have read something there as this person.
create table website_visits (
    conversation_id uuid not null references conversations (id) on delete cascade,
    website_id      uuid not null references websites (id) on delete cascade,
    primary key (conversation_id, website_id)
);
-- The permissions that count for a website: what the AI does there without asking each time.
create function may_there(sites text[]) returns text[] language sql stable as $$
    select coalesce(array_agg(key order by key), '{}') from permissions
    where conversation_id is null
        and (starts_with(key, 'site:' || sites[1] || ':') or starts_with(key, 'came-in:site:' || sites[1] || ':'))
$$;
