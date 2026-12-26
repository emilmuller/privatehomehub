-- What was the same in the folders of two computers when files were copied between them the last time: the path of each
-- file with what was in it. So it is clear on which side something has changed since. Computers that say which machine they
-- are go by that, because every sign-in makes a new device of them.
create table copies (
    one_machine text not null,
    one_folder text not null,
    other_machine text not null,
    other_folder text not null,
    files jsonb not null,
    copied_at timestamptz not null default now(),
    primary key (one_machine, one_folder, other_machine, other_folder)
);
