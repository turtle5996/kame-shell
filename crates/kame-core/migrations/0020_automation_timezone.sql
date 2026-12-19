-- The IANA zone the cron fields are read in; none means the server's.
ALTER TABLE automations ADD COLUMN timezone TEXT;
