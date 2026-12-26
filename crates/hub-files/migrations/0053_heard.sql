-- The hub now writes down what is said in recordings. It has not listened to those that it once found no text in.
delete from texts t
where exists (select from items i where i.blob = t.source and i.mime like any(array['audio/%', 'video/%', 'application/ogg']));
