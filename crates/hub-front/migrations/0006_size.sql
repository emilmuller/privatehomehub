-- Widgets on Home have the sizes of those on the desktop, and people choose them the same way.
alter table home_wishes add column if not exists size text;

comment on column home_wishes.size is 'small, medium or large. Empty if it is chosen for them.';
