-- Drafts are in the folder for them at the service, too, so that people can go on with them in another program.
alter table mailboxes add column syncs_drafts boolean not null default true;

-- Which mail there is which draft here.
create table draft_copies (
    id              uuid primary key default uuidv7(),
    mailbox         uuid not null references mailboxes on delete cascade,
    -- Null once the draft was sent or deleted here. Then the service has to let go of it as well.
    draft           uuid references drafts on delete set null,
    -- Its number there. Null if the service counts anew, until the hub has found it again.
    uid             bigint,
    message_id      text not null,
    -- The `changed_at` of the draft when it was the same here and there.
    version         timestamptz not null
);
create index on draft_copies (mailbox);
create index on draft_copies (draft);

alter table drafts
    -- What another program made of the text, for as long as nobody changes it here. It can do more than the hub.
    add column page text,
    -- Whether the page has colours, pictures between the words and such, which are lost once somebody changes the text.
    add column styled boolean not null default false,
    -- Whether the signature and the mail it answers go below the text. Another program may have put them into it.
    add column signs boolean not null default true,
    add column quotes boolean not null default true;

-- What the page calls a picture that it shows.
alter table draft_files add column cid text;
