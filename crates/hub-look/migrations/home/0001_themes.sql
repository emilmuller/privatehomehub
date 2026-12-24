-- Themes that somebody at home made, or had the AI make. The ones that come with the app are not in here. The AI may have
-- been here first, so nothing is assumed to be missing.

create table if not exists themes (
    id         uuid primary key default gen_random_uuid(),
    theme      jsonb not null,
    made_by    uuid,
    created_at timestamptz not null default now()
);

comment on table themes is
    'Themes for the apps that were made at home. Everyone at home can choose them. Make and change them with the deeds that begin with themes, because those check that every app can draw them.';
comment on column themes.theme is 'Its name, its colors, and the scene behind the sign-in and Home.';
comment on column themes.made_by is 'The person who made it. Only they and the owner can change it.';
