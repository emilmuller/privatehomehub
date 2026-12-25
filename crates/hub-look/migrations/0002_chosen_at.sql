-- Home shows the background of a theme that somebody has just chosen.
alter table theme_choice add column if not exists chosen_at timestamptz;

comment on column theme_choice.chosen_at is 'When they chose the theme, or turned on those of the seasons or holidays.';
