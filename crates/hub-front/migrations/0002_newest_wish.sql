-- A photo or a theme can be chosen for Home elsewhere, too. Whatever somebody decided last counts.
alter table home_wishes add column if not exists at timestamptz not null default now();

comment on column home_wishes.at is 'When they decided it. What they decided last counts.';
