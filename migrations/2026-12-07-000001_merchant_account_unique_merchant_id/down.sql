ALTER TABLE merchant_account
    DROP INDEX uq_merchant_account_merchant_id;

ALTER TABLE merchant_account MODIFY merchant_id TEXT NULL;
