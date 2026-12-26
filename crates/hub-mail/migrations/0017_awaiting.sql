-- Somebody waits for an answer to what they have sent.
alter table threads
    -- When they hear that there is none. Until now a mail with a reminder was snoozed, which took it out of the inbox.
    add column remind_at timestamptz,
    -- They have heard it, and it is in the inbox because of that.
    add column is_overdue boolean not null default false,
    -- What they wait for, if the AI noticed it.
    add column awaits text,
    -- The mails up to here were looked at for that, by the AI or by somebody who decided about it.
    add column awaited_at timestamptz;
create index on threads (remind_at) where remind_at is not null;

-- Whether the AI looks for that by itself.
alter table mailboxes add column follows_up boolean not null default true;
