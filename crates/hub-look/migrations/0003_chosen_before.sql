-- Whoever chose a theme before the hub noted when still chose it. Whatever they decided about Home since then counts more.
update theme_choice set chosen_at = '2026-12-24 00:00:00+00' where chosen_at is null;
