-- The highest number that a line of the page ever had. What rests on something that was taken away is deleted, so the lines
-- that are left don't say it, and somebody who still has the page open would mean another line with the same number.
alter table pages add column numbered integer not null default 0;
update pages set numbered = coalesce((select max(number) from lines where page = pages.id), 0);
