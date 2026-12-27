-- What is behind Home is one thing now, whatever they chose for it. They said something about the photo or the earth, and
-- whoever wanted neither of them wants nothing there.
insert into home_wishes (kind, id, show, at)
    select 'background', '', false, max(at) from home_wishes where kind in ('photo', 'earth') and show = false
    having count(*) = 2
    on conflict (kind, id) do nothing;
delete from home_wishes where kind in ('photo', 'earth');
