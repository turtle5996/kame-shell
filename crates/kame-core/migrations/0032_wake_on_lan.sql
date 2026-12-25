-- Wake-on-LAN, off until the user enables it for a server.
ALTER TABLE nodes ADD COLUMN wol_enabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE nodes ADD COLUMN wol_mac TEXT;
ALTER TABLE nodes ADD COLUMN wol_broadcast TEXT;
-- The server that sends the packet; all that are online when NULL. An id told by
-- another server may be unknown here, so it is not a foreign key.
ALTER TABLE nodes ADD COLUMN wol_relay_node_id TEXT;
