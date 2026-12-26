-- The hub can read these now. All others stay as they are, because looking at every scan again takes hours on a small
-- computer.
update texts set version = 0, tries = 0
where source in (select blob from items where name ~* '\.(doc|dot|rtf|ppt|pps|pot)$');
delete from taken_apart where item in (select id from items where name ~* '\.(doc|dot|rtf|ppt|pps|pot)$');
