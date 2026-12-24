-- A photo that is turned or replaced keeps the moment it was taken. Computers go by the date of a file to know whether
-- it is another one, so they get this instead. Null as long as the content is the one that came first.
alter table items add column edited_at timestamptz;

-- Also if somebody saves something else with the date that it had before.
create function note_edit() returns trigger language plpgsql as $$
begin
    new.edited_at := now();
    return new;
end $$;
create trigger note_edit before update of blob on items for each row
    when (old.blob is distinct from new.blob and old.audience = new.audience
          and coalesce(old.edited_at, old.taken_at) = coalesce(new.edited_at, new.taken_at))
    execute function note_edit();
