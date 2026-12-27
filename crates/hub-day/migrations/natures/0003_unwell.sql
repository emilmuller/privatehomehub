-- Someone who is ill at home cannot do what they usually do. What was read before does not say that, so it is read again.

delete from plan_natures;
alter table plan_natures add column if not exists unwell boolean not null default false;

comment on column plan_natures.unwell is 'Somebody is ill or injured then, and does not do what they usually do.';
