-- Guests connect to the hub itself and need no relay for that. The links from before lead to a page that is gone.
delete from guest_links;
alter table guest_links drop column relay;
