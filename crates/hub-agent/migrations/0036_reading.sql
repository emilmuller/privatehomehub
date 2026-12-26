-- What came in and does not have to look new to the person any more.

alter table arrivals
    -- The AI has marked it as read, such as a mail.
    add column is_read boolean not null default false,
    -- When the person marked it as unread again. The AI learns from that.
    add column unread_at timestamptz;
create index on arrivals (unread_at) where unread_at is not null;
