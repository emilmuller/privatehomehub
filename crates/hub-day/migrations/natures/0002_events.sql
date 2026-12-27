-- What a plan is like says its title and place. That must not outlive the plan, also not when it is only gone from here
-- because other people have it from now on.

delete from plan_natures;
alter table plan_natures add column if not exists event uuid not null references entities on delete cascade;
create index if not exists plan_natures_event on plan_natures (event);

comment on column plan_natures.event is 'One of the events with these words. Once it is deleted, so is this.';
