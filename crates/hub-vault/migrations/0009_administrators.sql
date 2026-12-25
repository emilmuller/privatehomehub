-- More than one person can take care of the hub.
alter table users drop constraint users_role_check;
alter table users add check (role in ('owner', 'administrator', 'member'));
alter table links drop constraint links_role_check;
alter table links add check (role in ('owner', 'administrator', 'member'));
