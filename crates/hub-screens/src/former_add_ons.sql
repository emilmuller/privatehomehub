-- Before the first public version, homes could send each other copies of pages. Such a page could only do what somebody had
-- allowed, through a role of its own. Nothing holds it back any more, so it is gone. What people saved with it stays.
do $$
declare
    guest record;
    saved text;
begin
    if to_regclass('hub.guests') is null then
        return;
    end if;
    delete from public.screens where brings ? 'add_on';
    for guest in select role, limits from hub.guests loop
        for saved in select value from jsonb_each_text(guest.limits -> 'tables') loop
            if to_regclass(format('public.%I', saved)) is not null then
                execute format('comment on table public.%I is %L', saved,
                    'From a page that another home had sent. The page was deleted.');
            end if;
        end loop;
        execute format('drop schema if exists %I cascade', guest.role);
        if to_regrole(quote_ident(guest.role)) is not null then
            execute format('revoke all on all tables in schema public from %I', guest.role);
            execute format('revoke all on schema public from %I', guest.role);
            execute format('revoke all on database %I from %I', current_database(), guest.role);
        end if;
    end loop;
    drop policy if exists guests_see on public.entities;
    drop policy if exists guests_add on public.entities;
    drop policy if exists guests_change on public.entities;
    drop policy if exists guests_delete on public.entities;
    drop policy if exists guests_see on public.links;
    drop policy if exists guests_add on public.links;
    drop policy if exists guests_delete on public.links;
    alter table public.entities disable row level security;
    alter table public.links disable row level security;
    drop function if exists hub.guest_kinds(boolean);
    drop table hub.guests;
end
$$;
