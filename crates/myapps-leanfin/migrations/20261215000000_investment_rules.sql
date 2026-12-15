-- Deposit suggestions: a rule says "a bank transfer matching this text is a
-- deposit into that investment account". A sync never writes a flow; the
-- matching transactions are shown as pending and written only on confirm.
CREATE TABLE leanfin_investment_rules (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    pattern    TEXT    NOT NULL,
    account_id INTEGER NOT NULL REFERENCES leanfin_investments(account_id) ON DELETE CASCADE
);

-- Transactions already confirmed or dismissed, so a suggestion appears once.
CREATE TABLE leanfin_investment_suggestions_done (
    transaction_id INTEGER PRIMARY KEY REFERENCES leanfin_transactions(id) ON DELETE CASCADE,
    outcome        TEXT NOT NULL CHECK (outcome IN ('confirmed', 'dismissed'))
);
