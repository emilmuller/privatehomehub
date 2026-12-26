-- Whoever was a contact is a person, and there is no other kind of people any more. See the migration of hub-home about
-- people and organizations, which has the columns for this. Until now nobody could say what is an organization, so that is
-- for them to do.
insert into people (id, at_home, about, birthday, phones, emails, addresses, links)
select id, false, about, birthday, phones, emails, addresses, links from contacts
on conflict (id) do update set phones = excluded.phones, emails = excluded.emails, addresses = excluded.addresses,
    links = excluded.links, about = excluded.about;
update entities set kind = 'person' where kind = 'contact' and id in (select id from people);

-- The birthdays of all people. If somebody has changed the view, what they made of it goes with the table that it read.
drop table contacts cascade;
do $$
begin
    if to_regclass('calendar_birthdays') is null then
        create view calendar_birthdays as
        select e.id, e.name || ' turns {years}' as title, p.birthday as day, true as yearly
        from people p join entities e on e.id = p.id
        where p.birthday is not null;
    end if;
end $$;

-- Whoever is known here has at least a name here, also if they are in the database of others. The hub fills in the names.
insert into entities (id, kind) select id, 'person' from known_people on conflict (id) do nothing;
insert into people (id, stands_in) select id, true from known_people k
where exists (select from entities e where e.id = k.id and e.kind = 'person') on conflict (id) do nothing;
do $$
begin
    if not exists (select from pg_constraint where conrelid = 'known_people'::regclass and contype = 'f') then
        alter table known_people add foreign key (id) references entities on delete cascade;
    end if;
end $$;

comment on table known_people is
    'What people and organizations are to the person whose private database this is, such as their mother. The id is that of a person or an organization, which may only stand in here for one in home. In home nobody is known to anybody in particular, so this table stays empty there. Nobody else may learn what stands here.';
comment on column known_people.emails is
    'Email addresses that this person said are theirs and that are not with the person itself. A list such as in people.';
