-- The folder that something was in before other people could see it, or before fewer could. If they choose the same people
-- again, it goes back there.
alter table items add column came_from uuid;
