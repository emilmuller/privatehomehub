-- Whoever wants to trick somebody chooses the name that stands in a mail, but hardly the address. So where a person or
-- another model decides about something because of it, the address is there as well, with what the hub knows about it.
alter table arrivals add address text not null default '';
alter table arrivals add written_by text not null default '';
