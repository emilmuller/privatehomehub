-- Something can be for several groups and people at once. That is a circle without a name, whose people are those in
-- `circle_people` and whoever is in one of these groups at the moment.
create table circle_groups (
    circle_id uuid not null references circles on delete cascade,
    -- A group with a name. Before one is deleted for good, whoever was in it takes its place.
    group_id uuid not null references circles,
    primary key (circle_id, group_id)
);

create index on circle_groups (group_id);
