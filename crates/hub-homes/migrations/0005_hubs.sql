-- What the hub of another home says about itself: which program it runs and which features it has.
alter table homes add column hub jsonb not null default '{}';
-- How often their hub has answered without taking this.
alter table waiting add column tries integer not null default 0;
