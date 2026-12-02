-- Просмотр оборота не меняет состав журнала. Старый выбор скрывал строки.
INSERT OR IGNORE INTO settings (key, value) VALUES ('home_show_transfer_turnover', '0');
