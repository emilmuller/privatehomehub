-- What programs want to know about things that only an AI can tell, and what it said. See judging.rs in hub-agent.
create table judgments (
    question  text not null,
    thing     text not null,
    title     text not null default '',
    answers   text[] not null default '{}',
    answer    text,
    asked_at  timestamptz,
    wanted_on date not null default current_date,
    primary key (question, thing)
);

comment on table judgments is
    'Questions that programs ask about the words of things, such as whether a task can wait while everyone is away. The hub answers them with an AI, and forgets those that no program has asked for a month. If an answer is wrong, change it here.';
