-- The device that a message was written on, so that the AI knows where the person is.
alter table inbox add column written_on uuid;
