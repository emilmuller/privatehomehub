-- The models that somebody wants for some kinds of work, by the name of the kind. Whatever is not there is up to the home.
alter table settings add column uses jsonb not null default '{}';

-- The hub picked these by itself. Now all tasks go to the model that was chosen for tasks.
update schedules set model = null;
