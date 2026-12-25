-- The AI of a home comes into a chat between homes once all of them have agreed, and then anybody there can bring it. So
-- the hub that keeps the chat also notes whom other homes let in.
alter table vouched add column home bytea;
-- Only these were noted until now.
update vouched set home = (select home from identities where is_ai limit 1);
delete from vouched where home is null;
alter table vouched alter column home set not null;
alter table vouched drop constraint vouched_pkey;
alter table vouched add primary key (chat, home, account);
