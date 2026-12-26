-- The mail that goes out below a draft, the way it came. What somebody passes on is kept from the beginning, because the
-- original can go meanwhile. For an answer, it is made when somebody needs it.
create table draft_originals (
    draft           uuid primary key references drafts on delete cascade,
    -- Its pictures have numbers, as in `pages`.
    html            text not null,
    pictures        jsonb not null,
    -- The same for programs that only show text.
    plain           text not null
);

-- Only the mail below the text shows it, as another program has put it there. Without the page of that program, it is
-- of no use.
alter table draft_files add column below boolean not null default false;
