-- Whether devices can reach the hub when they are not at home. Off until the owner wants it.
alter table hub add column away boolean not null default false;

-- What the network layer calls the devices that signed in. Only these get to the door from outside. A device stays here
-- after somebody signed out on it, because they may want to sign in again while they are away, until somebody signs it
-- out from another device.
create table known_devices (
    user_id        uuid not null references users on delete cascade,
    endpoint       bytea not null check (length(endpoint) = 32),
    key_thumbprint bytea not null check (length(key_thumbprint) = 32),
    came_at        timestamptz not null default now(),
    primary key (user_id, endpoint)
);
create index on known_devices (endpoint);

-- The same for whoever holds the link. Links from before this can only be used at home.
alter table links add column endpoint bytea check (length(endpoint) = 32);
create index on links (endpoint);
