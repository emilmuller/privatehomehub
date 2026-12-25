-- The hub chooses the photos for Home, and whether there is one at all is decided there, with everything else that can be
-- on it. What is left to somebody is to keep one photo.
delete from home_photos where item is null;
alter table home_photos drop column theme, drop column changes, drop column album, alter column item set not null;
