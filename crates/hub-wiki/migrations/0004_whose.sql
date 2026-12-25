-- Who the wiki of an account belongs to. They also know what their groups know, so a page of their own can rest on that.
alter table this_wiki add column person uuid;
