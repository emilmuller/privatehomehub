-- What the AI tells by looking at photos, and what it still has to look at. The hub decides everything by itself first, so
-- that nothing waits for the AI.

-- It may be a screenshot or a paper, or not.
alter table items add column sort_in_doubt boolean not null default false;
-- The AI has said what it is, so the hub does not decide it again.
alter table items add column sorted_by_ai boolean not null default false;
-- Another one of those that are nearly equal may be better. It is true for all of them.
alter table items add column best_in_doubt boolean not null default false;
-- Somebody has said that this is the best one.
alter table items add column best_by_hand boolean not null default false;
create index on items (audience, taken_at desc) where sort_in_doubt;
create index on items (audience, stack) where best_in_doubt;
update items set best_in_doubt = true where stack is not null and not stacked_by_hand;

-- The photo that stands for the album. Without one it is the newest.
alter table albums add column cover uuid references items on delete set null;
alter table albums add column cover_by_hand boolean not null default false;
create index on albums (cover) where cover is not null;
-- The hub made it, and the AI may find a better name and a cover.
alter table albums add column in_doubt boolean not null default false;
update albums set in_doubt = true where named_by_hub;

-- How many photos there were when the AI said that this is not worth an album. With far more it may be. Null if somebody
-- has deleted the album, and then it is not made again.
alter table occasions add column declined_with integer;

-- What it cost to show photos to the AI this month, and how much that may be before somebody is asked.
create table shown_to_ai (
    audience uuid primary key references audiences on delete cascade,
    month    text not null,
    dollars  double precision not null,
    most     double precision not null
);
