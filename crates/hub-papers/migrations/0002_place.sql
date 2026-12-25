alter table papers add column if not exists place jsonb;

comment on column papers.place is
    'Where the person sees it with its proposals: a conversation with the assistant (chat) or by mail (mail), and its id.';
