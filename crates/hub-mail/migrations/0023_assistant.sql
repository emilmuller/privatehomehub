-- Whether the assistant gets to see a mailbox. How much it does there by itself is kept with everything else that it does by
-- itself, in the database of the AI.
alter table mailboxes add column assistant boolean not null default true;
update mailboxes set assistant = access <> 'off';
alter table mailboxes drop column access;
