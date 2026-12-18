-- Token for the node's own `kame-core` API. Never part of an API response.
ALTER TABLE nodes ADD COLUMN api_token TEXT;
