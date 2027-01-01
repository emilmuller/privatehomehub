-- Lamps and appliances that another system showed instead of their plugs or bulbs, and that somebody wanted to have here as
-- well. Each becomes one of house_appliances with the first of its parts that connects, which can take days.
create table house_old_appliances (
    -- What it had there, so that a second import doesn't bring it twice. It stays when somebody removes the appliance.
    key       text primary key,
    name      text not null,
    kind      text not null,
    what      text,
    -- The name of its room there, if it isn't simply where its parts are.
    room      text,
    -- The keys of those that haven't connected yet, as in house_devices.
    parts     text[] not null,
    -- What it is here. That can be gone by now.
    appliance uuid,
    added_at  timestamptz not null default now(),
    -- Since when nothing is missing any more.
    done_at   timestamptz
);

comment on table house_old_appliances is
    'The lamps and appliances that were imported from Home Assistant. Those without done_at wait until all of their plugs or bulbs have connected. The appliances themselves are in house_appliances.';
