-- Whoever chooses a photo for Home wants to see it there, also when a theme was there before.
alter table home_photos add column chosen_at timestamptz not null default now();
