-- What is missing in the hub. The AI may have made tables with these names, so every column is added on its own.
create table if not exists feature_requests (
    id uuid primary key references entities on delete cascade
);
alter table feature_requests add column if not exists missing text not null default '';
alter table feature_requests add column if not exists idea text not null default '';
alter table feature_requests add column if not exists state text not null default 'open'
    check (state in ('open', 'coming', 'done', 'declined'));
alter table feature_requests add column if not exists answer text not null default '';
alter table feature_requests add column if not exists settled_at timestamptz;
alter table feature_requests add column if not exists found_by_hub boolean not null default false;
alter table feature_requests add column if not exists version text;
alter table feature_requests add column if not exists went_to_github_at timestamptz;
alter table feature_requests add column if not exists issue bigint;

create table if not exists feature_request_reasons (
    id uuid primary key default uuidv7()
);
alter table feature_request_reasons add column if not exists request uuid references feature_requests on delete cascade;
alter table feature_request_reasons add column if not exists at timestamptz not null default now();
alter table feature_request_reasons add column if not exists words text not null default '';
alter table feature_request_reasons add column if not exists person uuid references entities on delete set null;
alter table feature_request_reasons add column if not exists conversation uuid;
create index if not exists feature_request_reasons_request on feature_request_reasons (request);

comment on table feature_requests is
    'What people want from the hub that neither the app nor the assistant can do yet, for whoever builds the next version. One row for each. People see them in Settings > Customize. What it is called is the name in entities, which has a row with the same id and the kind feature_request. Delete that one to delete a request. The tool request_feature adds them. Those in home are for everyone there, those in private or in the database of a group only for whoever has that one.';
comment on column feature_requests.missing is 'What cannot be done today. Without private details, because it may be published on GitHub.';
comment on column feature_requests.idea is 'How it could work. Without private details, because it may be published on GitHub.';
comment on column feature_requests.state is
    'open, coming when it is built but not in the version that this hub runs, done, or declined when nobody is going to build it. When it is no longer open, set settled_at to now() and say in answer what came of it, such as where to find it.';
comment on column feature_requests.found_by_hub is 'Whether the hub found out by itself that it is done, so that people get a notice.';
comment on column feature_requests.version is 'The last version of the hub whose release notes were compared with it.';
comment on column feature_requests.issue is 'The number of its issue on GitHub.';
comment on table feature_request_reasons is
    'Every time that somebody wanted something in feature_requests, with their words. It never goes to GitHub.';
