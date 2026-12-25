-- What other homes share says what kind of file it is since folders and other files can be shared too. Until then there
-- were only photos and videos.
update items_elsewhere
set about = about - 'is_video'
    || jsonb_build_object('kind', case when about ->> 'is_video' = 'true' then 'video' else 'photo' end)
where not about ? 'kind';
