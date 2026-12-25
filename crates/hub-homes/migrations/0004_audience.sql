-- Who at home can see that something is shared: whoever can see the thing. That can also be a circle, whose id it is then.
alter table shares add column audience text not null default 'private';
update shares set audience = 'home' where is_open;
alter table shares alter column audience drop default;
alter table shares drop column is_open;
