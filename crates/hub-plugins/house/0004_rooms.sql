-- The rooms of the home, the floors that they are on, and which device is where. All of this is what people say, so it is
-- kept apart from house_devices, where everything follows what the devices say themselves.
create table house_floors (
    id   uuid primary key references entities on delete cascade,
    rank double precision not null default 0
);

create table house_rooms (
    id    uuid primary key references entities on delete cascade,
    floor uuid references house_floors on delete set null,
    rank  double precision not null default 0
);
create index house_rooms_floor on house_rooms (floor);

create table house_places (
    device uuid primary key references house_devices on delete cascade,
    room   uuid references house_rooms on delete set null,
    chosen boolean not null default false
);
create index house_places_room on house_places (room);

alter table house_devices add column their_floor jsonb;

comment on table house_floors is
    'The floors of the home. The name is in entities, and rank sorts them from the lowest to the highest. Not every home has any. To change them, use house.add_floor, house.change_floor and house.remove_floor.';
comment on table house_rooms is
    'The rooms of the home, with and without devices. The name is in entities, and two floors can each have a Bathroom. floor is empty if nobody has said where it is, and rank sorts the rooms of a floor. To change them, use house.add_room, house.change_room and house.remove_room.';
comment on table house_places is
    'Which room each device is in. chosen says that someone at home has decided it, and not the system that the device comes from. To change it, use house.change.';
comment on column house_devices.room is
    'The name of its room, from house_places. Two rooms can have the same name, and house_rooms says on which floor each of them is.';

-- Until now, a room was only a name that some devices had.
with named as (
    select lower(trim(room)) as same, mode() within group (order by trim(room)) as name, count(*) as many,
           uuidv7() as id
    from house_devices where trim(room) <> '' group by 1
), made as (
    insert into entities (id, kind, name) select id, 'room', name from named returning id
), rooms as (
    insert into house_rooms (id, rank)
    select id, row_number() over (order by many desc, name) from named join made using (id) returning id
)
insert into house_places (device, room, chosen)
select d.id, rooms.id, d.room is distinct from d.their_room
from house_devices d
left join named on named.same = lower(trim(d.room))
left join rooms on rooms.id = named.id
where d.room is not null or d.their_room is not null;

update house_devices d set room = e.name
from house_places p left join entities e on e.id = p.room
where p.device = d.id and d.room is distinct from e.name;
