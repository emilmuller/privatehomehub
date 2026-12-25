-- How much the assistant may do with the mail in a mailbox. Each word includes those before it.
alter table mailboxes add column access text not null default 'read'
    check (access in ('off', 'read', 'organize', 'send'));
update mailboxes set access = 'organize' where sorts;
alter table mailboxes drop column sorts;

-- Known in each mailbox by itself, so that they go with it, and so that nobody hears of them who must not see it.
drop table acquaintances;
create table acquaintances (
    mailbox         uuid not null references mailboxes on delete cascade,
    address         text not null,
    name            text not null default '',
    written         integer not null default 0,
    heard           integer not null default 0,
    last_at         timestamptz not null,
    primary key (mailbox, address)
);
insert into acquaintances (mailbox, address, name, written, heard, last_at)
    select b.id, w.party ->> 'address',
        coalesce((array_agg(w.party ->> 'name' order by w.at desc) filter (where w.party ->> 'name' <> ''))[1], ''),
        count(*) filter (where w.is_mine), count(*) filter (where not w.is_mine), max(w.at)
    from (
        select mailbox, at, is_mine, sender as party from mails where not is_mine
        union all
        select m.mailbox, m.at, m.is_mine, party
        from mails m, jsonb_array_elements(m.receivers || m.copied) party where m.is_mine
    ) w
    join mailboxes b on b.id = w.mailbox and b.address <> w.party ->> 'address'
    group by 1, 2;
