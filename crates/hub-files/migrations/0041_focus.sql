-- Where most is going on in a picture, as shares of its width and height. It stays in view where a photo is cut.
alter table looks add column focus_x real not null default 0.5;
alter table looks add column focus_y real not null default 0.5;
-- They are all measured again.
delete from looks;
