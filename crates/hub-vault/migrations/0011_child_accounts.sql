-- Accounts of children. Whoever looked after them before goes on doing that, so their rows in carers stay.
alter table users drop constraint users_role_check;
alter table users add check (role in ('owner', 'administrator', 'member', 'child'));
alter table links drop constraint links_role_check;
alter table links add check (role in ('owner', 'administrator', 'member', 'child'));
