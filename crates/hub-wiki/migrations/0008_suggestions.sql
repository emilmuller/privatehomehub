-- An instruction that the hub suggests because of what somebody does again and again, as {"applies_to", "text"}. It only
-- counts once they have added it.
alter table questions add column instruction jsonb;
