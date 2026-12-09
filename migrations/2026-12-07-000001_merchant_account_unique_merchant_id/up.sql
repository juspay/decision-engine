ALTER TABLE merchant_account MODIFY merchant_id VARCHAR(255) NULL;

-- The compose migrator replays every up.sql and MySQL has no ADD KEY IF NOT EXISTS
SET @has_unique_merchant_id := (
    SELECT COUNT(*) FROM information_schema.statistics
    WHERE table_schema = DATABASE()
      AND table_name = 'merchant_account'
      AND index_name = 'uq_merchant_account_merchant_id'
);
SET @add_unique_merchant_id := IF(
    @has_unique_merchant_id = 0,
    'ALTER TABLE merchant_account ADD UNIQUE KEY uq_merchant_account_merchant_id (merchant_id)',
    'DO 0'
);
PREPARE add_unique_merchant_id FROM @add_unique_merchant_id;
EXECUTE add_unique_merchant_id;
DEALLOCATE PREPARE add_unique_merchant_id;
