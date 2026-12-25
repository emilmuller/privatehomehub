-- Whoever writes from an address that nobody knows does not become known by writing again, or by being answered.

-- When there was mail with somebody for the first time.
alter table acquaintances add column first_at timestamptz;
with seen as (
    select mailbox, lower(sender ->> 'address') as address, at from mails
    union all
    select mailbox, lower(party ->> 'address'), at
    from mails, jsonb_array_elements(receivers || copied) as party where is_mine
), firsts as (select mailbox, address, min(at) as at from seen group by mailbox, address)
update acquaintances a set first_at = f.at from firsts f where f.mailbox = a.mailbox and f.address = a.address;
update acquaintances set first_at = last_at where first_at is null;
alter table acquaintances alter column first_at set not null;

create index mails_doubtful on mails (at) where doubts <> '[]';
create index mails_received on mails (at) where not is_mine;
