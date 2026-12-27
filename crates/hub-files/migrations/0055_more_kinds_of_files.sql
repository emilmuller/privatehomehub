-- Data, archives and files that are too large to be read say what they are about now. Those that had no text are looked
-- at again.
delete from texts t
where not exists (select from text_parts p where p.source = t.source)
  and exists (
      select from items i
      where i.blob = t.source and i.kind in ('file', 'enclosed')
        and not i.mime like any (array['audio/%', 'video/%', 'image/%', 'application/ogg'])
  );
