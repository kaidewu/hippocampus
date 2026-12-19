CREATE TABLE persona (
  key TEXT COLLATE "C" PRIMARY KEY NOT NULL CHECK (key IN ('profile', 'identity', 'ideology_values',
    'tastes_likes', 'dislikes_boundaries', 'communication_patterns')),
  content TEXT NOT NULL,
  updated_by TEXT NOT NULL,
  updated_hlc TEXT COLLATE "C" NOT NULL CHECK (length(updated_hlc) = 19));
