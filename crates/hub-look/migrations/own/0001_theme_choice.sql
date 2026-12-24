-- How the apps look for this person, on all of their devices. The AI may have been here first, so nothing is assumed to be
-- missing.

create table if not exists theme_choice (
    only_one boolean primary key default true check (only_one),
    theme    text not null default 'earth',
    seasons  boolean not null default false,
    holidays boolean not null default false,
    without  text[] not null default '{}'
);

comment on table theme_choice is 'The theme that this person chose for their apps. One row.';
comment on column theme_choice.theme is 'The id of a theme that comes with the app, such as earth, or of one from the table themes of the home.';
comment on column theme_choice.seasons is 'Whether the themes of the seasons take its place.';
comment on column theme_choice.holidays is 'Whether the themes of holidays take its place for a few days.';
comment on column theme_choice.without is 'The ids of the holiday themes that they turned off.';
