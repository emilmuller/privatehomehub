-- What a contact has said about coming to an event, and who has invited them by mail. Nothing if nobody asked them.
alter table ties add column reply text;
-- The person whose mailbox the invitation came from.
alter table ties add column invited_by uuid;
