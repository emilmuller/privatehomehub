-- Apple Home, Google Home, Alexa and other apps can use what is in the hub.
alter table house_devices add column in_other_apps boolean;

comment on column house_devices.in_other_apps is
    'Whether other apps, such as Apple Home, can use the device. Without a value it is decided by what it is: a lamp can be used there, and a lock can''t.';
