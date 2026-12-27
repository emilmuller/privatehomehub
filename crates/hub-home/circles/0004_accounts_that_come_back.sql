-- Set when the account of this person was removed, to that account. Whoever gets another one for them must not see what is in
-- here only because of that, or an administrator could. So this person is in the circle again with the same account, or when
-- somebody else in it has said that the new one is theirs. All zeros once that account is deleted for good.
alter table circle_people add waits_for uuid;
