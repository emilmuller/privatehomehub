-- Lamps, heaters and everything else that isn't smart itself, but that a plug, a relay or smart bulbs work. Each has a row in
-- house_devices as well, with the same id, which follows how its parts are.
create table house_appliances (
    id   uuid primary key references entities on delete cascade,
    kind text not null,
    what text
);

create table house_parts (
    part      uuid primary key references house_devices on delete cascade,
    appliance uuid not null references house_appliances on delete cascade,
    rank      double precision not null default 0
);
create index house_parts_appliance on house_parts (appliance);

alter table house_devices add column part_of uuid;

-- Going back to a restore point brings back the room of an appliance, but leaves house_devices alone.
alter table house_places drop constraint house_places_device_fkey;
alter table house_places add constraint house_places_device_fkey
    foreign key (device) references entities on delete cascade;

comment on table house_appliances is
    'Lamps, heaters and everything else that isn''t smart itself, but is controlled by smart devices, such as a floor lamp on a smart plug or a ceiling lamp with three smart bulbs. Each is a device as well, with the same id in house_devices. The name is in entities. To change them, use house.add_appliance, house.change_appliance and house.remove_appliance.';
comment on column house_appliances.kind is 'light, fan, or switch for everything else.';
comment on column house_appliances.what is
    'More exactly what it is, such as ceiling_lamp, pendant_lamp, floor_lamp, table_lamp, wall_lamp, string_lights, christmas_tree or heater.';
comment on table house_parts is
    'The devices that control each of the house_appliances, such as its plug or its bulbs. A device is a part of one appliance at most.';
comment on column house_devices.part_of is
    'The appliance that this plug or bulb controls. People mean that one, so leave out rows with part_of when you list or count devices.';
