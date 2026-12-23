-- Everybody uses one model for everything. A conversation has its own only when a program asks for that.
alter table settings add column model text;
-- The call that started a helper, so that its work can be seen where it was asked for.
alter table conversations add column call text;
