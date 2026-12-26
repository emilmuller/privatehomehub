-- The group at home that sees it, together with the homes that it is shared with. Without one, everyone at home does.
alter table posts add column circle uuid;
create index on posts (circle) where circle is not null;
