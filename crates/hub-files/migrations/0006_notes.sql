-- What programs that use files as a drive want to remember about them (WebDAV properties). The hub only keeps it.
create table drive_notes (
    item      uuid not null references items on delete cascade,
    namespace text not null,
    name      text not null,
    xml       bytea not null check (octet_length(xml) <= 65536),
    primary key (item, namespace, name)
);
