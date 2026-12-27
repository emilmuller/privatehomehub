-- Whether a password is hard to guess, as the app said that it was chosen or typed in. The hub never sees one. Only such a
-- password gets somebody in from the internet, so null does not.
alter table users add column password_is_strong boolean;
create or replace view accounts as select * from users where removed_at is null;
