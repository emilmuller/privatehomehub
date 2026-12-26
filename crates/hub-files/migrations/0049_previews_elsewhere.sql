-- Previews of photos from other homes that somebody here has looked at, so that they are quick, and there while the other
-- home is offline. They go as soon as the photo is no longer shared. The bytes are in the folder `cache`, which is in no
-- backup: see `kept.rs`.
create table previews_elsewhere (
    item uuid not null references items_elsewhere on delete cascade,
    size text not null,
    blob bytea not null,
    len bigint not null,
    used_at timestamptz not null default now(),
    primary key (item, size)
);
