-- An artwork keeps more than one view (the picture, and the design without its background);
-- `vector` holds them one after another, like `media_embeddings.vectors`.
ALTER TABLE artwork_embeddings ADD COLUMN view_count INTEGER NOT NULL DEFAULT 1 CHECK (view_count >= 1);
