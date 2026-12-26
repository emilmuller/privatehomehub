-- Copies of one photo: smaller ones out of a chat, the same file from two phones. They stand behind the original.

-- The photo of which this is a copy, for which it does not matter whether it is in another folder.
alter table items add column copy_of uuid references items on delete set null;
-- Which version of the hub has looked for copies of it.
alter table items add column copies_with text;
create index on items (copy_of) where copy_of is not null;

-- What the picture is like in a few squares, and numbers by which to find others like that.
alter table looks add column print bytea not null default '';
alter table looks add column traits int[] not null default '{}';
create index on looks using gin (traits);
-- They are all measured again.
delete from looks;

alter table deeds drop constraint deeds_what_check;
alter table deeds add constraint deeds_what_check
    check (what in ('album', 'screenshots', 'papers', 'alike', 'copies'));

-- Another picture in the same place is not a copy of anything.
create function forget_copy() returns trigger language plpgsql as $$
begin
    new.copy_of := null;
    new.copies_with := null;
    return new;
end $$;
create trigger forget_copy before update of blob, audience on items for each row
    when (old.blob is distinct from new.blob or old.audience <> new.audience) execute function forget_copy();
