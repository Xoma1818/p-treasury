-- Одна запись на бюджет. После обновления все прежние итоги сохраняются.
INSERT INTO settings(key, value) VALUES (
    'bank_transfer_settings',
    '{"toOwnBank":true,"toMarketplace":true,"toPeople":true,"fromOwnBank":true,"fromPeople":true}'
);
