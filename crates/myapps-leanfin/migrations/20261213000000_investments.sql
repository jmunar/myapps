-- Invest tab: which accounts are investment accounts, and the money that
-- crossed their boundary. A row in leanfin_investments is the opt-in;
-- asset_category stays a display badge.
CREATE TABLE leanfin_investments (
    account_id    INTEGER PRIMARY KEY REFERENCES leanfin_accounts(id) ON DELETE CASCADE,
    tracked_since TEXT    NOT NULL           -- YYYY-MM-DD, the baseline date
);

-- Money crossing the boundary of an investment account, at market value. Only a
-- tracked account can have flows: the key is to its tracking row.
CREATE TABLE leanfin_investment_flows (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES leanfin_investments(account_id) ON DELETE CASCADE,
    date       TEXT    NOT NULL,             -- YYYY-MM-DD
    amount     REAL    NOT NULL CHECK (amount <> 0),  -- + into, - out; gross
    -- Withheld on a withdrawal only, never negative, never more than what left.
    tax        REAL    NOT NULL DEFAULT 0
               CHECK (tax >= 0 AND (tax = 0 OR (amount < 0 AND tax <= -amount))),
    -- 'manual': the Money moved card; 'form': the Update value form (one per
    -- date, replaced on save); 'indexa': replaced wholesale by each import.
    source     TEXT    NOT NULL DEFAULT 'manual'
               CHECK (source IN ('manual', 'form', 'indexa')),
    note       TEXT
);
CREATE INDEX idx_investment_flows_account_date
    ON leanfin_investment_flows(account_id, date);
