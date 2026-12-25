-- A hub that was restored from a backup counts its transactions on from there, so the same number can mean another
-- change than before. The cursor for the tree and the wall says from which era it is, and this table says up to which
-- change of an era the hub still knows everything.
create table eras (
    number int generated always as identity primary key,
    id     uuid not null unique,
    -- Everything before this transaction was in the backup.
    first  xid8 not null
);
