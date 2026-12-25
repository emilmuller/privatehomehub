-- How often the one who puts the wiki in order was asked about what it had put on no page.
alter table tidying add column times_asked int not null default 0;
alter table tidying drop column asked_again;
