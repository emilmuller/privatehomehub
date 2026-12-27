-- The colors to pick from are now those of macOS. Whoever picked one of the old ones gets the one closest to it, and colors
-- from other programs stay as they are.

alter table calendars alter column color set default '#0088FF';

create temporary table new_colors (before text primary key, after text not null) on commit drop;
insert into new_colors values
    ('#3F7AE0', '#0088FF'),
    ('#2F7FE0', '#00C0E8'),
    ('#00A3BF', '#00C3D0'),
    ('#12A383', '#00C8B3'),
    ('#4CAF50', '#34C759'),
    ('#A0B52B', '#34C759'),
    ('#E8B021', '#FFCC00'),
    ('#F0803C', '#FF8D28'),
    ('#E5534B', '#FF383C'),
    ('#E0559A', '#FF2D55'),
    ('#D9578C', '#FF2D55'),
    ('#A45BD6', '#CB30E0'),
    ('#7B61D9', '#CB30E0'),
    ('#6D66E3', '#6155F5'),
    ('#7A8794', '#8E8E93');

update calendars set color = after from new_colors where before = upper(color);
update events set color = after from new_colors where before = upper(color);
