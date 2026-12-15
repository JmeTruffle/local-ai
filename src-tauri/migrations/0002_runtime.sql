-- Model profiles for the managed runtime. Only typed, range-checked values;
-- the Rust layer turns them into an allowlisted command line. Flags shared by
-- every profile (Flash Attention on, f16 KV cache, vision on CPU, --fit off,
-- MTP off) are fixed policy in code until they are tuned with measurements.
CREATE TABLE model_profiles (
    id            TEXT PRIMARY KEY NOT NULL,
    name          TEXT NOT NULL,
    sort_order    INTEGER NOT NULL,
    ctx_size      INTEGER NOT NULL CHECK (ctx_size BETWEEN 512 AND 131072),
    gpu_layers    INTEGER NOT NULL CHECK (gpu_layers BETWEEN 0 AND 999),
    parallel      INTEGER NOT NULL CHECK (parallel BETWEEN 1 AND 8),
    cache_ram_mib INTEGER NOT NULL CHECK (cache_ram_mib BETWEEN 0 AND 65536),
    port          INTEGER NOT NULL CHECK (port BETWEEN 1024 AND 65535)
) STRICT;

INSERT INTO model_profiles (id, name, sort_order, ctx_size, gpu_layers, parallel, cache_ram_mib, port)
VALUES
    ('bonsai-8k',  'Bonsai 8K',  1,  8192, 99, 1, 0, 8080),
    ('bonsai-16k', 'Bonsai 16K', 2, 16384, 99, 1, 0, 8080);
