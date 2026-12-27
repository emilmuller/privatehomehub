-- PDFs have previews too: their first page. Its shape is that of the page, because the file has none of its own.
alter table previews add column width integer, add column height integer;

insert into preview_jobs (blob) select distinct blob from items where mime = 'application/pdf' and blob is not null
    on conflict (blob) do update set tries = 0;
