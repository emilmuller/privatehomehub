-- What a file held before it got new content. It is a part of the file and goes wherever the file goes, except to others:
-- they only see what the file holds now.
alter table items add column replaced_at timestamptz check (replaced_at is null or kind = 'part');
-- Programs save again and again, so what they leave is deleted after a while. Something that somebody meant to keep
-- stays as long as the file.
alter table items add column stays boolean not null default false check (not stays or replaced_at is not null);
create index on items (parent, replaced_at) where replaced_at is not null;

-- Something in the trash whose content another file has taken over. Whoever still looks for it gets that one.
alter table items add column became uuid references items on delete set null;
-- That one held the same already.
alter table items add column was_same boolean not null default false;
create index on items (became) where became is not null;
