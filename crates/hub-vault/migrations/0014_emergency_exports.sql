-- When the contact last made a copy, so that whoever the things belong to can see it. It stays when the access ends.
alter table emergency_contacts add column exported_at timestamptz;
