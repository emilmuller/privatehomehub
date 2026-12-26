-- The apps follow the system and have no themes any more. Without a photo, the earth is behind Home.
update home_wishes set kind = 'earth' where kind = 'theme';
drop table if exists theme_choice;
drop table if exists _theme_choice_migrations;
