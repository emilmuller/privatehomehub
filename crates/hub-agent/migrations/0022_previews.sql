-- The rows that a call would change, while somebody looks at a preview of it. That is exactly what happens when they apply it.
alter table calls add column planned jsonb;
