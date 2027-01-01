-- Automations can use devices of plugins as well, so the smart home knows something about them that no plugin does.
alter table house_devices add column from_smart_home jsonb;

comment on column house_devices.from_smart_home is
    'What the smart home adds to details, such as that somebody set it by hand while an automation wants something else.';
