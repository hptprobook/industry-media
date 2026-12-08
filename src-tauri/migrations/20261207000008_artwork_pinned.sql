-- Orders the user fetched by code (any status). A queue sync keeps them.
ALTER TABLE artwork_orders ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1));
