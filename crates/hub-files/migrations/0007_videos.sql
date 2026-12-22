-- How long a video is.
alter table items add column seconds real;

-- Videos, HEIC and AVIF have previews now.
insert into preview_jobs (blob) select distinct blob from items where kind = 'video' on conflict do nothing;
update preview_jobs set tries = 0;
