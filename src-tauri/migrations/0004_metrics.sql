-- Stage 4 (docs/STAGE4_PLAN.md, sections 4.6, 5.2, 6.2; owner decision 2026-12-22).
--
-- Reply metrics are written once, with the final reply; older replies keep
-- NULL and the UI shows only what is there. The reasoning mode is a mode id
-- (`fast` | `normal` | `deep`), mapped to the server's `reasoning_effort` in
-- Rust; NULL on a reply means no mode was sent (unsupported server, v0.3.0),
-- NULL on a conversation means "the default from settings".

ALTER TABLE messages ADD COLUMN ttft_ms INTEGER CHECK (ttft_ms IS NULL OR ttft_ms >= 0);
ALTER TABLE messages ADD COLUMN answer_ms INTEGER CHECK (answer_ms IS NULL OR answer_ms >= 0);
ALTER TABLE messages ADD COLUMN prompt_tps REAL CHECK (prompt_tps IS NULL OR prompt_tps > 0);
ALTER TABLE messages ADD COLUMN prompt_ms INTEGER CHECK (prompt_ms IS NULL OR prompt_ms >= 0);
ALTER TABLE messages ADD COLUMN prompt_n INTEGER CHECK (prompt_n IS NULL OR prompt_n >= 0);
ALTER TABLE messages ADD COLUMN draft_n INTEGER CHECK (draft_n IS NULL OR draft_n >= 0);
ALTER TABLE messages ADD COLUMN draft_accepted INTEGER
    CHECK (draft_accepted IS NULL OR (draft_accepted >= 0 AND draft_n IS NOT NULL AND draft_accepted <= draft_n));
ALTER TABLE messages ADD COLUMN reasoning_mode TEXT
    CHECK (reasoning_mode IS NULL OR reasoning_mode IN ('fast', 'normal', 'deep'));
ALTER TABLE messages ADD COLUMN reasoning_budget INTEGER
    CHECK (reasoning_budget IS NULL OR reasoning_budget >= 0);

ALTER TABLE conversations ADD COLUMN reasoning_mode TEXT
    CHECK (reasoning_mode IS NULL OR reasoning_mode IN ('fast', 'normal', 'deep'));

-- KV cache type, one value for K and V. Measured on the owner's PC
-- (docs/STAGE4_RESEARCH.md): 16K with q8_0 stays in VRAM and processes the
-- prompt ~2.8x faster than f16, perplexity 2.0754 vs 2.0750. 8K keeps f16.
ALTER TABLE model_profiles ADD COLUMN cache_type TEXT NOT NULL DEFAULT 'f16'
    CHECK (cache_type IN ('f16', 'q8_0'));
UPDATE model_profiles SET cache_type = 'q8_0' WHERE id = 'bonsai-16k';
