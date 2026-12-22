-- Says at once who should look again, whoever changed something. A message is a topic and the user it is for, or only
-- the topic if it is for everyone. PostgreSQL leaves out what it has said already in the same transaction.
create function tell(topic text, audience uuid) returns void language sql as $$
    select pg_notify('files', topic || coalesce(' ' || a.owner, '')) from audiences a where a.id = audience;
$$;

-- For tables with an audience. Something that moves from one to the other concerns both.
create function tell_audience() returns trigger language plpgsql as $$
begin
    if tg_op <> 'INSERT' then perform tell(tg_argv[0], old.audience); end if;
    if tg_op <> 'DELETE' then perform tell(tg_argv[0], new.audience); end if;
    return null;
end
$$;
create trigger tell after insert or update or delete on items for each row execute function tell_audience('files');
create trigger tell after insert or update or delete on albums for each row execute function tell_audience('albums');

-- For what belongs to an item. When the item itself is deleted, it has said so.
create function tell_item() returns trigger language plpgsql as $$
declare it uuid := case when tg_op = 'DELETE' then old.item else new.item end;
begin
    perform tell(tg_argv[0], i.audience) from items i where i.id = it;
    return null;
end
$$;
create trigger tell after insert or delete on album_items for each row execute function tell_item('albums');
create trigger tell after insert or update or delete on tags for each row execute function tell_item('tags');
create trigger tell after insert or update or delete on comments for each row execute function tell_item('talk');
create trigger tell after insert or delete on hearts for each row execute function tell_item('talk');

-- A picture can be shown now.
create function tell_preview() returns trigger language plpgsql as $$
begin
    perform tell('files', b.audience) from blobs b where b.id = new.source;
    return null;
end
$$;
create trigger tell after insert on previews for each row execute function tell_preview();
