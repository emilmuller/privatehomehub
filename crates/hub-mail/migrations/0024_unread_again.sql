-- When somebody marked it as unread after the assistant had marked it as read. Whoever does that again and again for the
-- same sender is asked whether such mail should stay unread.
alter table mails add column unread_again_at timestamptz;
create index on mails (mailbox) where unread_again_at is not null;
