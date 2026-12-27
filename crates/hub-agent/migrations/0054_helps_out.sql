-- What is obvious and can be undone, the AI does by itself from now on, unless somebody has chosen less. Until now, everyone began
-- with suggestions. What it does with mail stays as it is.
update settings set autonomy = 'helps_out', levels = '{"mail": "suggests"}' || levels where autonomy = 'suggests';
alter table settings
    alter autonomy set default 'helps_out',
    alter levels set default '{"mail": "suggests"}';
