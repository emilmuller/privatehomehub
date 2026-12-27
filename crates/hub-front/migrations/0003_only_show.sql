-- The hub chooses where things are and how large, so people only say what they always or never want to see.
alter table home_wishes drop column if exists size;
alter table home_wishes drop column if exists place;
