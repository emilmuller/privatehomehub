-- The logos of companies that write to the person, from their own websites. They are here and not where everybody's are,
-- because they say who somebody has mail from.
create table logos (
    -- Such as `shop.example`.
    site text primary key,
    -- Another one with each new picture. Nothing if there is no logo that anybody would recognize, or if it is the logo of
    -- somebody else.
    id uuid unique,
    picture bytea,
    -- What it looks like from far away, to notice when two sites have the same one.
    print bytea,
    -- The site that the picture came from.
    source text,
    look_again_at timestamptz not null
);

-- The site of whoever checked where a mail came from, which is empty if nobody did. A service does it for all mail of a
-- mailbox or for none. So if somebody else says it about one mail, it was most likely whoever sent that.
alter table mails add column checked_by text;
