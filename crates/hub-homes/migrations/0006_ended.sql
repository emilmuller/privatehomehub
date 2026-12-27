-- What nobody shares any more because the thing itself is gone. Whoever restores it shares it again with the same homes.
create table ended_shares (like shares including defaults);
alter table ended_shares
    add primary key (home, area, item),
    add foreign key (home) references homes on delete cascade,
    add column ended_at timestamptz not null default now();
create index on ended_shares (item);
