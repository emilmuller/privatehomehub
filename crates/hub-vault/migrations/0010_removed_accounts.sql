-- An account that was removed stays for a while, so that it can be restored. Nobody can sign in to it until then.
alter table users add column removed_at timestamptz;

-- Those in use. Whoever asks for an account means one of these.
create view accounts as select * from users where removed_at is null;
