-- What the AI has to know in every conversation of a project is on a page of the wiki now, see hub-wiki.
alter table projects drop column if exists about;
