-- Dividends received inside a tracked manual account, typed once a month on
-- the Update value form (net of withholding). They are a part of the account's
-- gain, shown apart from price change; they are not money crossing its boundary.
CREATE TABLE leanfin_investment_dividends (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES leanfin_investments(account_id) ON DELETE CASCADE,
    date       TEXT    NOT NULL,             -- YYYY-MM-DD, the entry's as-of date
    amount     REAL    NOT NULL CHECK (amount > 0),
    UNIQUE (account_id, date)
);
