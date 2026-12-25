-- The parts of a page that repeat earlier mails have a mark now. What nobody designed was only kept if somebody wanted to
-- see it, and the hub makes it again when somebody opens it.
delete from pages using mails where mails.id = pages.mail and not mails.is_designed;
