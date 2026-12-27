alter table conversations
    -- How hard the AI thinks there. Null is the usual effort of its model.
    add effort text,
    -- The calls that gave a helper something to do, because it can be asked again.
    add calls text[] not null default '{}';
update conversations set calls = array[call] where call is not null;
alter table conversations drop call;
-- The same for everything that its person says. Null is the usual effort of each model.
alter table settings add effort text;
