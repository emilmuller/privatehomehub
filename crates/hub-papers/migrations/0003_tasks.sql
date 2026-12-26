-- What a letter asks for is a task on a list, whether it has a day or not. What was added as a reminder is in a calendar,
-- and stays there like an event.
update paper_proposals
set what = what - 'type' || '{"type": "event"}'
where what->>'type' = 'reminder' and state in ('adding', 'added');

update paper_proposals
set what = jsonb_strip_nulls(jsonb_build_object(
    'type', 'task',
    'name', what->>'title',
    'due', coalesce(what->>'due', what->'when'->>'first', left(what->'when'->>'start', 10)),
    'notes', what->>'notes',
    'who', what->>'who'))
where what->>'type' in ('reminder', 'chore');

comment on table paper_proposals is
    'Events and tasks that the hub would add because of a paper. The person decides about each in the app. Do not change the state here, because that adds nothing.';
comment on column paper_proposals.thing is
    'The event or task it became, in this database or in one that the person shares with others.';
