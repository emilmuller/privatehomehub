-- Whether a mail that came in still has to be shown to the assistant, which handles new mail in the mailboxes where the
-- person has turned that on.
alter table mails add column is_to_hand_over boolean not null default false;
create index on mails (at) where is_to_hand_over;
