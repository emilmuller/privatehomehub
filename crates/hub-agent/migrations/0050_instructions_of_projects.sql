-- What the AI should do in a project is on a page of the wiki now, see hub-wiki. So this is only about the name.
alter table projects rename column open_words to open_name;
update projects set open_name = split_part(open_name, E'\n', 1);
