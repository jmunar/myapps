# Idea 07: LeanFin — an Invest tab: where did this year's savings come from?

> **Status: phases 0–3 implemented** (FEAT-125). Phase 4 (trades, price feed,
> cost basis) is deliberately not started: the doc holds it until phase 1 has
> been read for months and a broker CSV and a price source exist.
>
> **Phase 0, measured on a real Indexa account (111 days):** `inflows` and
> `outflows` are the **day's** amounts, not running totals; `portfolios[]` is
> **newest-first** (the import takes the greatest date, not the last row) and
> weekends repeat Friday's row rather than stopping; the latest row's
> `total_amount` equals `return.total_amount`; a response is about 1 KB per day
> plus a fixed ~20 KB projection block, so the whole series is fetched. Four
> `tax_outflows` appeared (0.52, 5.93, 3.79, 1.23) all with `outflows = 0`: tax
> taken inside the account when a fund is sold, already part of the value, so
> the import writes no flow for it (the schema ties tax to a withdrawal). No
> withdrawal, mixed day, traspaso or closed account has been seen, so a
> withdrawal's tax is recorded as 0 until one is checked by hand and the
> closed-account archive exception is not built.

## Summary

Add an **Invest** tab to LeanFin that splits savings into what you *earned
minus spent* and what your investments *gained*, and shows each investment
account's gain next to the money you put into it.

The only thing LeanFin does not know today is **how much money moved between
the bank and each investment account**. It has every balance (bank, Indexa,
manual) but not the deposits and withdrawals behind them, so a deposit and a
market gain look identical in a balance chart. Record those moves and the
rest follows from arithmetic, with no new bank-side labelling:

```
savings            = change in (bank balances + investment balances)
investment gain    = change in an account's value − money moved into it
earnings − costs   = savings − investment gain + tax withheld   (what is left)
```

Goals:

- **Q1.** For any calendar year: how much of the savings came from earnings
  minus costs, and how much from investments, month by month.
- **Q2.** For each investment account: the gain per month, and the gain
  against the capital put in (invested vs value over time, and return %).
- Your three accounts work on day one: Indexa Capital (API), a manual account
  of funds, and a manual account of shares plus cash, the last two typed in
  once a month.
- Spanish fund taxation is represented honestly: gains are pre-tax and
  unrealised until a withdrawal, and tax withheld on a withdrawal is its own
  line rather than hiding in "costs".
- Typing stays at about one extra number per month per manual account.

Non-goals: tax computation or declaration help, price feeds, benchmarks and
forecasts, multi-currency (EUR only, like the aggregated balance), per-holding
results. [Share events](#share-events-what-they-would-buy) are weighed below
and deferred.

## Current state

| Piece | Today | Role here |
| --- | --- | --- |
| `leanfin_balance_snapshots` | One value per account and day: `INDEXA` (daily, backfilled at link time) or `MANUAL` (what you type) | Gives the value of an account on any date. **Unchanged** |
| `balance::get_balance_series` | Daily series per account: bank accounts walked from transactions, every other type carried forward from the last entry | Source of both the bank balance and the carried-forward investment value |
| `balance::get_aggregated_balance_series` | Sums **every** non-archived EUR account, including a car or a loan | Not usable for savings: it mixes in assets that are not savings, and cannot tell a deposit from a gain. The Invest tab sums bank accounts plus *tracked* investment accounts only |
| `accounts::record_manual_value` | The "Update value" form upserts the day's `MANUAL` snapshot | Gains an optional "money moved" field |
| `csv_import::import_csv_balances` | A second way to write `MANUAL` snapshots, for any dates, via `/leanfin/accounts/manual/{id}/import-csv` | Stays values-only, so on a tracked account every deposit in the imported months would read as gain. Its success page says so ("N values imported, no money moved recorded") and links to the Money moved card |
| `indexa::PortfolioPoint` | Reads `date` and `total_amount` from `/performance` and discards the rest | The payload also carries `inflows`, `outflows` and `tax_outflows` (see the fixture in `services/indexa.rs`). `Returns` already parses `investment`, `pl` and `net_amounts` |
| `period` | Windows of whole days, weeks or months | A calendar year in month buckets is a small addition (manual balances arrive monthly, so day and week buckets would be misleading) |
| `asset_category` | A badge on manual accounts | Stays a badge. "Is an investment account" becomes its own table |
| Bank transactions and labels | A transfer to a fund is an outflow, perhaps labelled "Savings" | Not used for the split, so unlabelled transfers cannot skew it. Used later to *suggest* deposits |
| `ops.rs` | Only `add_transaction` | Gains the flow actions, so the command bar can record a deposit |

## The model

### One new input: flows

A **flow** is money crossing the boundary of an investment account, valued at
market value on the day: positive into the account (deposit), negative out of
it (withdrawal), plus the tax withheld if it was a withdrawal. Nothing else
counts as a flow. Buying shares with cash already in the account, a dividend
landing in it, a fund switch *inside* Indexa, a price move: all of these change
the value without crossing the boundary, so they are part of the gain.

**A withdrawal's amount is gross**: what left the account, before tax. The bank
receives the amount minus the tax. Withdraw 1,000 with 40 withheld and the bank
shows +960; the flow is −1,000 with tax 40, never −960. The form labels the
field that way ("Withdrawn from the account, before tax"), and the schema
refuses a negative tax, a tax on a deposit, and a tax larger than the
withdrawal.

### The identity

For a window `(a, b]` (dates after `a`, up to and including `b`), with `V(d)`
the value of an account on `d` (last entry on or before `d`, as in the Balance
tab) and `B(d)` a bank balance. **The engine never filters on `archived`**:
every bank account and every tracked investment account contributes for as
long as it has data, so archiving only hides an account from lists and a
closed year cannot change when an account is later archived. An account whose
baseline ([below](#tracking-starts-somewhere)) falls after `a` counts from its
baseline: its `V(a)` and `B(a)` are its value on that date, so only changes
from then on enter the headline as well as the split.

That only works if archiving does not freeze a value that is not 0, and today
it can: the syncs read only `archived = 0` accounts and the Update value form
opens only for them, so an account archived while it still holds 5,000 stays at
5,000 forever, and the matching 5,000 that went to another account reads as
earnings in every later window. Two rules close that:

- **A bank account whose latest value is not 0 is archived through a
  confirmation** that states the value and records a final balance: 0 by
  default, for an account that really is empty, or the value you type for one
  that still holds money but is no longer synced (a lapsed consent you will not
  renew), which archives it frozen at that value and invents no withdrawal. It
  has **one date field, default today**, because the money left earlier and a wrong
  date moves it between months or years. The date must not be before the
  account's latest snapshot (that snapshot would stay the latest value) or
  after today. The 0 goes through `record_balance_snapshot`, an upsert on
  account, type and date, **never** delete-and-insert as `record_manual_value`
  does: a bank snapshot has transactions pointing at it (`snapshot_id`, `ON
  DELETE SET NULL`), and deleting it would silently break the balance walk,
  which is what migration `20260516010000` exists to prevent. Three things the
  helper does not do for it: the call passes its own timestamp,
  `{date}T23:59:59Z` (the usual one for ITAV, XPCD and ITBD is *now*, which
  would ignore the date); it uses the type of the account's latest snapshot (a
  bank has no single type) and sets any other snapshot already on that date to
  the same value; and it sets the account's cached `balance_amount` to it,
  which the helper never touches. A value within 0.01 of 0 counts as 0, the tolerance the
  existing check already uses. A closed bank account cannot be synced to reach
  0 by itself, which is why the confirmation exists.
- **A tracked investment account whose latest value is not 0 cannot be
  archived.** The refusal says what to do: for a manual account, type 0 in
  Update value together with the withdrawal (a flow, with its tax); for Indexa,
  the import brings it to 0 once the account is emptied. The message is its own
  EN/ES string, because the banner `archive_account` shows today is fixed to
  "unallocated transactions". Archiving never writes a flow, so a flow always
  comes from the form, the Money moved card or Indexa. **One exception, built
  only if phase 0 shows that Indexa answers a closed account with an error:** an
  Indexa account whose last import failed gets the bank confirmation (final
  balance 0, a date), which also writes one withdrawal flow of its last value, tax
  0, on that date, in the same transaction. The account cannot close itself and
  is archived, so no import will count the flow twice. Any gain since the last
  import reads as earnings, and any tax as a cost, which the confirmation says.

Any other account (a car, a loan, a property, an untracked one) archives in one
click, as today, and the existing refusal for unallocated transactions is
unchanged. An account archived before this ships with a value that is not 0 is
cleared by unarchiving it and closing it the same way; one query tells which.

```
G_acc  = V(b) − V(a) − Σ flows(a, b]            investment gain of one account
ΔBank  = Σ B(b) − B(a)                          bank accounts only
F      = Σ flows(a, b]                          all tracked accounts
T      = Σ tax withheld(a, b]
Savings          = ΔBank + Σ(V(b) − V(a))       = ΔBank + F + ΣG
Earnings − costs = ΔBank + F + T                the residual
```

so `Savings = (earnings − costs) + investment gain − tax on withdrawals`, exactly,
by construction.

A year, with made-up numbers. Deposits: 4,000 to Indexa, 2,000 to the funds,
1,000 to the shares account; one withdrawal of 1,000 from the funds with 40
withheld, so the bank received 960. Gains: Indexa 380, funds 150, shares 420.

| | |
| --- | ---: |
| Earnings − costs (the bank moved +2,960, flows are +6,000, tax added back is +40) | 9,000 |
| Investment gain (380 + 150 + 420) | 950 |
| Tax withheld on the withdrawal | −40 |
| **Savings** (= bank +2,960, investments +6,950) | **9,910** |

Withheld tax is added back to the residual and shown as its own line: it is
tax on a gain that accrued over earlier years, and calling it a cost of this
year's earnings would mislead.

### Return

Gain per period is in euros and exact. The percentage is one **Modified
Dietz** return over the whole window (the year), `r = G / (V(a) + Σ wᵢ·flowᵢ)`
with `wᵢ` the fraction of the window left after the flow; for an account whose
baseline falls inside the window, `a` is its baseline. It is the standard
approximation when you know the flows but only month-end values, which is
exactly your situation. It is shown only when the capital at work (the
denominator) is positive and at least **a quarter of the capital put to work**
(`V(a)` plus the window's deposits); otherwise it shows "—" rather than a
nonsense number. That covers an emptied account (10,000 held from 1 January
and redeemed with 10,030 on 10 January has a denominator of 245 against a
floor of 2,500, and would read 12% for a 0.3% move) and a late deposit (4,000
arriving on 20 December into an empty account, with 8 of gain, has a
denominator of 120 against a floor of 1,000, and would read 6.6% for a 0.2%
move). The floor is a fixed constant, to be revisited if real data is noisier.
There is no monthly return and no chaining of months: the monthly bars are in
euros, and one rule decides whether the year's percentage is shown.

### Tracking starts somewhere

Your manual accounts have months of history with no flows recorded; computing
gains over it would call every past deposit a gain. So an investment account
has a **tracked since** date that acts as its baseline: `V` on that date is the
starting value (0 if the account has no entry on or before it), gains are
computed from it forward, and flows dated on or before it are ignored because
the value already contains them.

- **Indexa:** the day before the first valuation, when the account held
  nothing. Its opening deposit is then a flow like any other, which also
  matches the bank-side outflow it caused. "First valuation" is the earliest
  date in the `/performance` response, **not** the earliest stored snapshot:
  the link handler only logs a failed history backfill and never retries it, so
  an account would otherwise be tracked from its link day with a balance of 0
  behind it, and its whole balance would read as gain in the first month. The
  import writes it when it creates the row and afterwards only moves it
  **earlier** (`MIN(old, new)`), so a response that ever starts later, such as a
  trailing window, cannot roll a closed year's baseline forward; it also
  upserts any missing snapshots, which repairs that case.
- **Manual account:** you pick it when you opt the account in, defaulting to
  the last entry before 1 January, so "this year" works at once. Last year can
  be filled in later with **"Change start date"**, next to "Stop tracking": it
  moves the date and deletes nothing, because older flows are stored as typed
  and only ignored by the engine until the date reaches them, so moving it
  back makes them count and you then add that year's flows.
  When there is no entry on or before the date (at opt-in or after a move), the app cannot tell an account
  *opened* this year from one you only *started typing into LeanFin* this year,
  so it asks: "Was this account funded from your bank after this date?" Yes:
  tracked from the day before its first entry, and that first value is
  recorded as a deposit. No: the first entry is the baseline and no flow is
  written. Guessing would count an existing 10,000 account added in March as
  10,000 of earnings.
- **Bank account:** the same rule, without the question. Its baseline date is
  the earlier of its first snapshot and the earliest transaction **linked to
  that snapshot**, and its value is the balance on that date; what happened
  before is not seen. Linked ones only, because `myapps backfill` inserts older
  transactions linked to the latest snapshot, and the balance walk never reads
  those, so counting them would move the baseline into months the series
  cannot rebuild. The engine
  takes this from a query, **not** from `get_balance_series`, which pads flat
  points back to the start of the requested window and would make an account
  linked in June look known since 1 January. Otherwise an account linked in
  March with 5,000 in it would add 5,000 of earnings in March.
- **The split starts where nothing is hidden.** Before an account's baseline
  its deposits and spending are unknown, and would read as costs or earnings.
  For a window, the Savings card splits only from the *latest* baseline date
  among the accounts whose baseline value is **non-zero** (a credit card with a
  negative balance hides activity too) and whose baseline falls **on or before
  the window's last day**. An account that held nothing at its baseline (a new
  Indexa account, one opened with a deposit) cannot be hiding earlier activity
  and does not move the start. The split also **never starts before the
  earliest bank baseline**: Indexa returns its whole history but a bank link
  reaches back about 90 days, so a window with no bank account in it would show
  an Indexa deposit as earnings. Such a window shows only the change in
  balances, unsplit, and the card says "no bank data before 12 Mar". An account
  whose baseline lies after the window is simply not in it, as if untracked, so linking an account never changes a
  year that closed before it. It does move the start inside the window that
  contains its baseline: link a bank account with 3,000 in it in September and
  this year is split only from its baseline, while last year keeps its split.
  Earlier months show the change in balances, unsplit, and the card says which
  account sets the start ("split from 12 Jun, set by 'Bank B'").

## Proposed UX

### Invest tab (`/leanfin/invest`)

A new nav item after Balance. One year at a time, `◀ 2026 ▶` (buttons, so
the nav swipe is not involved), month buckets.

**The current year ends where the slowest account does.** Bank and Indexa data
are at most a day or two behind (Indexa stops on Friday over a weekend) and
manual balances arrive once a month, so on 12 December a deposit made on the 5th
would show as a cost with no gain until the funds account is updated. A bank
whose consent has lapsed, which the sync skips, would hide the other side of a
transfer the same way. The window therefore ends at the *oldest latest-snapshot
date among every non-archived bank account, Indexa account and tracked manual
account* (the cut date), and the card names the account that sets it: "as of
30 Nov, waiting for 'Funds'". A lapsed bank consent holds it back until the
account is re-authorized or archived. Data after that date is not used by this
tab yet (the Balance tab still shows it). In early January the cut date can
still be in the previous year: the selector then opens on the year that
contains the cut date, and a later year shows only the waiting note, no chart.

**Window edges are labelled.** That rule only covers the running year. At the
start and the end of any year, the card names each tracked manual account whose
last entry on or before that edge is not dated on it ("Funds: last entry
12 Dec"). A deposit made between that entry and 31 December has already left
the bank but is not in the value yet, so it moves from one year's earnings −
costs to the next. The label is the warning; the cure is a balance as of the
edge (see [the date of an entry](#recording-money-moved-manual-accounts)).

1. **Savings card.** The year's savings as the headline (the change in
   balances over the whole year), with the split under it from the split
   start: earnings − costs, investment gain, tax on withdrawals, each labelled with
   its span ("investment gain, from 12 Jun"). When the split
   starts inside the year a muted fourth line, "before 12 Jun, unsplit", holds
   the rest, so the figures always add up to the headline. Below, a
   chart of monthly stacked bars (earnings − costs, gain, tax) with a line for
   cumulative savings. Tapping a month lists that month's gain per account
   and the flows behind it, as the Balance chart lists transactions.
2. **By account.** One row per tracked account: value, invested to date,
   gain this year, return this year, and gain since tracking began. Gain and
   return cover the whole year whatever the split start is, so a card line
   labelled with a later start can be smaller. A `table-cards` table, so it
   collapses to cards on a phone.
3. **Invested vs value.** For one account (a dropdown, "All" by default):
   invested capital as a filled area and the value as a line over it. The gap
   between them is the gain, in either direction. They are deliberately not
   stacked: Chart.js stacks only values of the same sign, so a gain below zero
   would be drawn from the axis instead of cutting into the invested band,
   exactly in the periods this view is for. Beside it, the monthly gain per
   account as bars.
4. **Money moved.** The year's flows, newest first, with add and delete for
   manual ones. Indexa's, once synced, are shown read-only.

A manual account in the investment or crypto category that is not tracked yet
is listed with a "Start tracking" button, because deposits to an untracked
account read as costs (see the limits below); any other manual account can opt
in from its own menu. Indexa accounts need no button: the import tracks them.
Opting in can be undone: **"Stop tracking"** (manual accounts only) deletes the
account's tracking row (its flows go with it, by the foreign key), after a confirmation
that says every year since the baseline changes, because its deposits read as
costs again. It is also the way out for an account opted in by mistake (a car),
which archiving would refuse while it holds a value. A tracked manual
account that gained a lot but has no money moved this year says so, which is
the quickest way to spot a forgotten deposit.

### Recording money moved (manual accounts)

The monthly **Update value** form gets two optional fields under the value:

- **Deposited (+) or withdrawn (−) since the last entry**, saved as a flow
  dated on the same as-of date as the balance. A withdrawal is the amount
  that left the account, before tax.
- **Tax withheld (withdrawals only)**, always shown: hiding it until the amount
  is negative would need a page script and its attribute test, and the server
  already refuses a tax on a deposit.

Leave them empty and nothing is recorded, so the monthly routine is the same
as today plus one number when money moved. The fields parse an empty string as
none, as `deserialize_optional_id` already does for ids in
`balance_evolution.rs` (a plain `Option<f64>` fails on the `amount=` an empty
number input posts), and an amount of 0 counts as empty, because the schema
refuses a flow of 0. A rejected amount or tax (tax on a deposit, tax above the
withdrawal) returns a visible error and writes nothing, snapshot included:
`manual_value_submit` today logs a failed write and redirects as if it had
worked, which would lose the month's balance without a word.

Saving the form is **idempotent per date**, like the balance it sits next to:
the flow is written in the same transaction as the snapshot (both or neither),
and a *filled* amount **deletes that date's `form` flows and inserts the new
one** there, as `record_manual_value` already does for the snapshot. An **empty field leaves an existing flow alone**: it is
never pre-filled, because the page cannot know which date will be picked (the
date input is set to today by script), and treating "empty" as "delete" would
drop a date's deposit when you only meant to correct that date's balance. A
flow is removed from the "Money moved" card, which lists every one. So a double
tap, or a corrected amount or sign, cannot double a deposit, and fixing a
balance cannot remove one. A deposit re-entered under a *different* date is
not replaced; it shows in the Money moved list, where it is deleted. When the
real date matters (a
deposit made on the 5th, or one that crosses a month end), add it from the
Invest tab's "Money moved" card with its own date instead. A fund-to-fund
*traspaso* is entered as a withdrawal on one account and a deposit on the
other, with the same amount and no tax. They cancel in the identity, so
nothing marks them as special yet.

**The date of an entry is the day the balance is *as of*.** A balance written
on 2 March for the end of February should be dated 28 February, which the
form already allows (back-dated entries are history). Otherwise a month's gain
lands in the next one. Because people write a month-end balance in the first
days of the next month, the default date is today **except in the first five
days of a month, when it is the last day of the previous one**, and it stays
editable. The server computes it (a pure `default_entry_date(today)` over
`chrono::Local`, unit-tested for 3 January (the previous 31 December), 5 March (the last day of
February), 6 March (6 March) and a leap day) and renders it
as the input's `value`, so today's inline script goes away: its
`valueAsDate = new Date()` reads the UTC day, so between midnight and 01:00
(02:00 in summer) in Spain the form already shows yesterday, and a rule built
on it would be a day off exactly at the edges it exists for. Every manual
account gets the same default, with no lookup of whether it is tracked.

### Indexa

Nothing to type, and no button. The **import** reads `/performance` and, in one
transaction per account, upserts the snapshots, replaces the account's Indexa
flows, updates the cached balance, and **creates the `leanfin_investments` row
if it is missing**, with *tracked since* set to the day before the earliest date
in the response (afterwards it only ever moves earlier). It runs when an account is linked and in the daily sync, so
every Indexa account is tracked from its first run: one linked while Indexa was
unreachable is picked up by the next daily run, and yours, already linked, by
the first daily run after this ships. Because it reads the whole series and
replaces rather than appends, a run that was missed heals at the next one
instead of leaving a stale value or a deposit behind as fake gain (see the open
questions). You never type a flow on this account, and the app refuses it if you
try, because the same deposit would be counted twice.

### Phone

The tab is built for a phone first: charts stack, the table becomes cards,
the year selector is two buttons. Charts and buttons are already skipped by
the nav swipe.

## Spanish funds: what deferral changes

Two of your accounts hold funds, where tax is due only when money leaves the
fund, and a *traspaso* between funds is not a withdrawal.

- **Gains are pre-tax and unrealised.** The tab says so wherever it shows a
  gain: it is mark-to-market, not money you can spend.
- **Tax shows up on withdrawals**, withheld by the provider. The app records
  the amount (typed, or from Indexa's `tax_outflows`) and never computes it:
  rates and brackets are not LeanFin's business and change.
- **Traspasos do not distort the split**, since both legs are flows that
  cancel. What they cost is *cost basis*: the receiving fund's "invested" is
  the market value that arrived, not what you originally paid, so its gain
  looks smaller than its taxable gain.
- **"What would I net if I cashed out today"** needs that basis carried
  through each traspaso. It is the one question about deferral the v1 model
  cannot answer, and is listed as a later step rather than half-answered with
  a guessed number.

## Share events: what they would buy

Your shares account is one number a month, and that already answers Q1 and Q2
for it: dividends land as cash inside the account, buying and selling inside
it are not flows, and the gain is total return. What would recording events
(buy, sell, dividend, fee) add?

| | Flows only (v1) | + dividends | + trades and prices |
| --- | --- | --- | --- |
| Gain per month and year (Q1, Q2) | exact | exact | exact |
| Price change *vs* dividends | one number | **split** | split |
| Realised *vs* unrealised gain | no | no | yes (FIFO) |
| Result per holding, allocation | no | no | yes, needs prices |
| Replaces the monthly balance | no | no | only with a price feed |
| Help with the tax return | no | dividend total | gains by FIFO lot |
| Typing | 1 number + deposits | + 1 number a month (dividends received) | every trade, or a broker CSV |

**What the split is worth.** In a year when prices fall 400 and dividends pay
1,000, flows-only says "investments +600". Whether that is "improvement in
investments" or "earnings" is a judgement the app should not make for you: with
dividends recorded, the Savings card shows three segments, *earnings − costs*,
*dividends* and *price change*, and you read them as you like. That is the
only thing events add to your two questions, and the cost is one monthly
number (dividends received, net of withholding) on the same form.

**What trades and prices would add is real but mostly not what you asked.**
Realised-versus-unrealised and per-holding results are about *which* shares and
*when*, not *how much*. Doing them properly means typing every trade (or
importing the broker's CSV, a format that differs per broker and that I have
no sample of) and a price source for holdings, which is the hard part: free
quote APIs are unreliable, scraping is brittle, and typing monthly prices per
holding is more work than typing one balance. The broker's annual report
normally already has the realised gains for the tax return, so LeanFin would
not be the source of truth.

**Recommendation.** Ship flows (v1). Then add dividends as the first event,
only on accounts that want them. Hold trades and prices until a
broker CSV and a price source exist and the v1 tab has proved it is read.

## Data model

One migration in `crates/myapps-leanfin/migrations/` (timestamp after
`20261212000000`, the newest across all crates, so none collide). Both tables
carry the `leanfin_` prefix the authoriser needs.

```sql
-- Which accounts are investment accounts, and from when gains are computed.
-- A row is the opt-in; asset_category stays a display badge.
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
    amount     REAL    NOT NULL CHECK (amount <> 0),  -- + into, − out; gross
    -- Withheld on a withdrawal only, never negative, and never more than what
    -- left the account.
    tax        REAL    NOT NULL DEFAULT 0
               CHECK (tax >= 0 AND (tax = 0 OR (amount < 0 AND tax <= -amount))),
    -- 'manual': the Money moved card, any number per day.
    -- 'form':   the Update value form; the handler deletes the date's form
    --           flows and inserts the new one in one transaction.
    -- 'indexa': replaced wholesale by each import (delete, then insert), one
    --           row per day and direction, so a day with both an inflow and an
    --           outflow is two rows and the tax CHECK holds for the outflow.
    source     TEXT    NOT NULL DEFAULT 'manual'
               CHECK (source IN ('manual', 'form', 'indexa')),
    note       TEXT
);
CREATE INDEX idx_investment_flows_account_date
    ON leanfin_investment_flows(account_id, date);
```

Money is `REAL`, like every other amount in LeanFin; sums are rounded to cents
at display. A separate table keeps `Account` (a `FromRow` struct with several
hand-maintained `SELECT`s) untouched, and keeps flows on their own dates:
a deposit dated the day it left the bank puts it in the right month of
earnings − costs, which a flow attached to the next balance entry would not.

No environment variable, no new dependency (Chart.js is already served), and
nothing held in memory beyond a request.

## Server design

- `services/invest.rs`: the engine, as **pure functions over plain slices**
  (values, flows, bank balances in; per-month gain, return and savings split
  out) so the identity and Modified Dietz are unit-tested without a database.
  A thin async layer loads the series with the existing `get_balance_series`.
  It returns `Result`, and the page shows an error card instead of figures when
  any account fails to load: unlike the usual `unwrap_or_else(… Default::default())`
  it must not default per account, because a missing account is a wrong number,
  not an empty page.
  Accounts that are not `EUR` or not owned by the user are skipped. Archived
  ones are **not** (see [the identity](#the-identity)).
- `invest.rs` (routes): the page, a `/invest/data` JSON endpoint behind
  `call_script` like Balance, and the flow create and delete handlers. Every
  handler checks that the account belongs to the user and is tracked, since an
  account id in a form is user input.
- `ops.rs`: `record_investment_flow`, `track_investment(account, date)` (an
  upsert on *tracked since*, so it also serves "Change start date") and
  `untrack_investment` (the last two for manual accounts; the Indexa import
  creates its own row), called by both the handlers and the command bar ("deposited 500 into Funds"). `record_investment_flow` takes an executor and a `source`,
  like `record_balance_snapshot`, so the Update value form can run it inside the
  snapshot's transaction: the command bar and the Money moved card pass
  `manual`; the form passes `form` and its open transaction, and for `form` the
  function first deletes that date's `form` rows. The rules (tracked, tax) live
  once. It **refuses a hand-typed flow on an Indexa account**: its flows come from the API, and the
  same deposit would be counted twice. The only exception is the closed-account
  archive above, if it is built.
- Handlers escape every string they print (account names, flow notes) with
  `components::html_escape`, except in `<option>` bodies, which are not a safe
  sink for it (see AGENTS.md): the account dropdown is filled by `invest.js`
  from the JSON payload with `new Option(name, id)`, which sets text, not HTML.
- `static/invest.js` reads its base path and options from data attributes and
  its data from a `call_script` payload. A test asserts the attributes are
  still rendered. Classes are prefixed `leanfin-invest-`, the table uses the
  shared `table-cards`.
- New strings go in `i18n.rs`, EN and ES.
- Indexa: one function, `import_performance(pool, account, &Performance)`,
  kept apart from the HTTP fetch so a test can feed it a canned response. In
  one transaction it upserts the snapshots, deletes and re-inserts the
  account's `indexa` flows (one row per day and direction, so no unique index
  is needed), sets the cached `balance_amount` from the row with the greatest
  date (the last row is the latest valuation, not necessarily today's: a
  weekend ends on Friday), and creates the `leanfin_investments`
  row first (or moves its *tracked since* earlier, never later), because the
  flows reference it. `PortfolioPoint` gains `inflows`, `outflows` and `tax_outflows` as
  `Option<f64>` read with `unwrap_or(0.0)`, as `Returns` does (`#[serde(default)]`
  covers a missing key but not a `null`), so a missing or null field reads as 0
  instead of failing the whole parse. A row the database refuses, or an empty `portfolios`, **fails
  that account's import**: the transaction rolls back to the previous state and
  the failure is logged and notified like any other sync failure. It is not
  skipped, because a skipped row would leave a flow out and read as a gain.
  `backfill_indexa_history` and `sync_indexa_account` both call it.
  `record_balance_snapshot` becomes generic over the executor (`impl
  sqlx::SqliteExecutor<'_>`; existing callers keep passing `&pool`), so the
  import and the bank closing 0 can run it inside their transaction instead of
  committing snapshot by snapshot. `/portfolio`
  is no longer called, so `get_portfolio`, `Portfolio` and its parse test are
  deleted, and the text that says only `/portfolio` is called goes with them:
  the module comment in `indexa.rs`, the doc comment on `sync_indexa_account`,
  and the Indexa section of `docs/architecture.md` (endpoint table, payload
  logging, sync diagram). `get_performance` calls `save_payload` **only when the
  status is an error or the parse fails**: a daily success would keep a whole
  valuation history per account per day for 120 days in `leanfin_api_payloads`
  on a 4 GB machine, but a failed fetch or parse should leave its body to read. The import's own
  failures (a refused row, an empty `portfolios`) happen after the text is
  gone, so its error names the day and the row's values instead. That
  keeps `save_payload` and the `pool` and `account_id` parameters in use, so
  clippy's `-D warnings` has nothing to flag after `get_portfolio` goes.

## Failure modes and limits

| Situation | What happens |
| --- | --- |
| A deposit is forgotten | It counts as gain, and earnings − costs is lower by the same amount. A month with a large return and no flow is the tell; the later suggestions from bank transfers are the real fix |
| A deposit is entered twice | The opposite error, same size. Saving the form again for the same date replaces its flow, so only a deposit re-entered under a *different* date, or in "Money moved" as well as the form, can double; both show in the Money moved list |
| A bank account is archived | If its latest value is not 0, archiving asks for confirmation and records a closing 0, because archiving stops its data and a frozen 5,000 would read as earnings forever. Once it is 0 nothing changes: the engine does not filter on `archived`, so closed years keep their numbers |
| A tracked investment account is archived | Refused while its value is not 0: type 0 and the withdrawal in Update value first, or, for Indexa, let the import bring it to 0 |
| A closed Indexa account that no longer answers | Its import fails and is notified, and it never gets another snapshot, so the cut date stays on its last day: **the tab stops advancing there and names the account** (later years show only the waiting note). Whether this can happen depends on what Indexa returns for a closed account (phase 0): with zeros the import reaches 0 and the row disappears. With an error, the archive confirmation accepts that account (below), which closes it and moves the cut date on |
| A closed bank account is unarchived | Its closing 0 stays, and the balance it comes back with reads as earnings in the month of the first sync. Rare, and not handled |
| A bank or tracked investment account is deleted | Delete cascades its snapshots, transactions and flows, so closed years that included it change. The confirmation for those accounts says so and points to archiving, which keeps the history |
| A window with no bank data (before the first bank account was linked) | Only the change in balances, unsplit; the card says "no bank data before <date>" instead of calling an Indexa deposit earnings |
| A bank account is linked mid-year | Its baseline is its earliest snapshot or transaction. If it already held money, this year is split only from there, set by that account and named on the card; years that closed before it keep their split |
| A manual entry is not dated on 31 Dec (or 1 Jan) and money moved after it | A deposit between the last entry and the year edge has left the bank but is not in the value, so it moves from one year to the next. The card names the account and its last entry date at each edge |
| The Indexa import failed when the account was linked | The account is untracked until the next daily run, which tracks it from the earliest date in `/performance` and upserts the missing snapshots, so the first month does not show the whole balance as gain |
| It is mid-month and a manual account is not yet updated | The tab ends at that account's last entry and says so, instead of showing the recent deposit as a cost |
| A bank consent has lapsed | The sync skips the account, so the tab ends at its last snapshot and names it ("waiting for 'Bank A'") until it is re-authorized or archived, instead of showing a transfer's second leg without its first |
| A *traspaso* in transit across a month end (a few days) | Enter each leg on the day it shows in that account's balance. Earnings − costs dips by the amount for that month and recovers the next; the year is unaffected unless the month end is 31 December |
| Bank and provider disagree on the date of a transfer by a day or two | The amount can sit in the neighbouring month; a year total is unaffected unless the date straddles 31 December |
| Balance typed a few days late with the wrong as-of date | The month's gain lands in the next month: see "the date of an entry" above |
| An investment account is not tracked | Deposits to it leave the bank and are not flows, so they read as costs. The tab lists untracked manual accounts of the investment or crypto category with a "Start tracking" button; Indexa accounts are tracked by their first import |
| An account is opted in by mistake | "Stop tracking" deletes its row and flows after a confirmation; its deposits read as costs again in every year since the baseline |
| A tracked account in a non-EUR currency | Skipped, like the aggregated balance, so its deposits read as costs too |
| Indexa unreachable, or a daily run missed | The next run reads the whole `/performance` series and upserts the missing snapshots and replaces the flows in one transaction, so a missed month end heals and a failed run leaves the previous state whole. Carry-forward alone would leave a stale value next to a late flow: a fake loss in one month and a fake gain in the next |
| A taxed withdrawal on Indexa before phase 0 has seen one | Its tax is left at 0 rather than guessed (see the open question below). Until it is checked, the tax reads as a cost of the year if `outflows` is gross, or as a loss in the gain if it is net, by the size of the tax; compare the two figures when checking |

## Alternatives considered

- **Compute earnings − costs from labelled bank transactions** (a "transfer"
  label that means "not income or expense"). It needs every transfer labelled
  and trusts every label, and a missed one silently skews the year. The
  residual is wrong only when a *flow* is missed, and flows are few. Kept as
  an optional cross-check line later.
- **Store a cumulative "invested" figure on each snapshot.** Simplest for
  Indexa, whose API reports `net_amounts` that way, but editing one past
  manual entry would shift every later figure, and a flow could not carry its
  own date.
- **A `net_flow` column on `leanfin_balance_snapshots`.** One fewer table, and
  "unknown" is NULL. But it ties a flow to the day the balance was written, so a
  deposit made on the 5th lands wherever you typed the balance.
- **Use `asset_category = 'investment'` as the opt-in.** The category is a free
  choice on manual accounts and fixed to `investment` on Indexa ones, so it
  cannot say whether an account has been opted in, and *tracked since* needs a
  home anyway. One table holds both, and leaves `Account` (a `FromRow` struct)
  alone.
- **Time-weighted return only.** Needs a valuation at every flow. Modified
  Dietz needs only what you have.

## Decisions

- **Savings means bank accounts plus tracked investment accounts.** A car, a
  loan or property revalued in Balance is not a saving.
- **Gains are shown gross.** Tax appears only when it is actually withheld.
- **Dividends count as investment gain** until recorded separately.
- **A flow carries its own date**, not the balance entry's.
- **The calendar year with month buckets** is the unit, not the 30d/10w/6m/12m
  selector: manual accounts have one point a month, and a week or day bucket
  would put a month of gain in whichever day you typed it.
- **Every investment account's baseline is explicit**, never inferred from
  "the first flow", because a month with no deposit is legitimate.
- **Archiving never rewrites history.** The engine keeps archived accounts in
  every window; archiving only hides them from lists. To make that safe,
  archiving a non-zero bank account records a closing 0 after a confirmation,
  and a non-zero tracked investment account cannot be archived until its value
  is 0.
  Deleting an account does rewrite history, so its confirmation says so.
- **Indexa is imported whole, not recorded day by day.** A `/portfolio` call returns one day,
  so a missed run would lose that day's value and flow for good and turn a
  deposit into fake gain. The daily sync reads `/performance` instead and
  upserts the snapshots and replaces the flows in one transaction, so every run
  repairs the ones before it and one call does the job of two.

Open questions for phase 0, which settle *how* the import reads the payload,
not whether it is needed:

- Are `inflows`, `outflows` and `tax_outflows` the day's amounts or running
  totals? If running totals, the day's flow is the difference between
  consecutive days (or the change in `return.net_amounts`).
- Does `outflows` already include `tax_outflows`? That decides whether the
  withdrawal's gross amount is `outflows` or `outflows + tax_outflows`. It can
  only be measured on a withdrawal, and the stored payloads (120 days) may hold
  none; until one is seen the parser records `outflows` with tax 0 and the
  first taxed withdrawal gets checked by hand.
- Can a day carry both an inflow and an outflow? The schema allows it (one row
  per direction), but the parser should be checked against a real mixed day.
- How big is a `/performance` response for your oldest account? It is fetched
  and parsed in full once per account per day. If that is too much for the 4 GB
  machine, the import could fetch a trailing window and replace only the flow
  rows inside it (*tracked since* only moves earlier, so it is safe).
- What do `/performance` and the daily sync return for an emptied or closed
  Indexa account: zeros, a status, or an error? Only an error leaves the account
  stuck at its last value and the tab stuck on its date (see the failure table),
  and only then is the closed-account archive above built; with zeros the import
  reaches 0 by itself.
- Does a *traspaso* into or out of the Indexa account appear in `inflows` or
  `outflows`? Its Indexa leg can only come from the import, because a
  hand-typed flow on that account is refused; the other leg is typed on the
  manual account. If Indexa reports nothing, that leg has nowhere to be entered
  and the refusal needs an escape hatch: settle it before phase 1 ships.

## Implementation plan

Each phase ships on its own and is useful without the next one.

0. **Measure, no code.** From the stored `/portfolio` payloads (kept 120
   days) compare `inflows`, `outflows` and `tax_outflows` on consecutive days
   with a known deposit; fetch one `/performance` and compare
   `return.net_amounts` with the daily figures and `return.pl` with the gain
   the identity would give; look for a withdrawal to see whether `outflows`
   includes the tax, and for a traspaso into or out of Indexa to see whether it
   shows as an inflow or outflow, and for what an emptied or closed account
   returns if one exists (otherwise Indexa's support can say); check that the row with the greatest date in
   `portfolios[]` is the latest valuation (not necessarily today's: a weekend
   ends on Friday) and that its `total_amount` equals what `/portfolio` returns
   on the same day, because the import takes the cached balance from it; and
   note the response size. This decides how the import reads the payload. An
   empty `portfolios` counts as a failed import.
1. **Engine, tables, Invest tab, flows, Indexa import.** The migration;
   `services::invest` with unit tests; the tab (savings card, by-account table,
   invested-vs-value chart, money-moved list); opt-in with *tracked since*; the
   two fields on the Update value form; `ops` actions; and the changes the
   engine's rules depend on: the bank archive confirmation and the refusal for
   tracked investment accounts, the delete warning, the server-side default
   entry date and the window-edge labels. The Indexa **import**
   (`import_performance`, see Server design) runs when an account is linked and
   daily in the sync, where it replaces the `/portfolio` call, and creates the
   tracking row itself. Your account is already linked, so the link-time path
   (`ON CONFLICT DO NOTHING`) never runs for it: its first daily run after this
   ships tracks it. The parser, the import and the baseline are needed for it
   regardless (phase 0 has already measured the payload). It is one function
   run on a schedule, so a missed run heals at the next. All three accounts
   work from here.

   Integration tests: the tab renders for a seeded user; another user's account
   and flow ids are refused (404, not a silent empty page); names and notes are
   escaped; amount, date and tax validation (tax on a deposit, tax above the
   withdrawal, a negative tax, a flow for an untracked account, also from the
   command bar); saving the Update value form twice for one date
   leaves one flow, a failing flow insert leaves no new snapshot, an empty amount
   and tax (posted as empty strings) save the balance, and on a date that
   already holds a flow they leave it; a rejected tax returns an error and
   writes no snapshot; "Stop tracking" removes the row and the flows, after
   which the account archives in one click; the script's data
   attributes are rendered; a hand-typed flow on an Indexa account is refused; the
   CSV import's success page on a tracked account saying no money moved was
   recorded;
   `default_entry_date`; the delete confirmation naming the rewrite for a bank
   or tracked account and not for a car; "Change start date" moving back and
   making an older stored flow count without deleting any; a bank whose older
   transactions were linked by a backfill keeping its baseline at the first
   snapshot's range; the account dropdown names arriving as text, not HTML. Archiving: a non-zero bank account
   closes with a 0 (or a typed final balance, frozen) written as an upsert and
   the cached `balance_amount` set to it,
   on an account that has a linked transaction and a same-day snapshot, and on
   an ITAV account the entered date is honoured; a date before the latest
   snapshot, or in the future, is refused; a non-zero tracked account, manual
   or Indexa, is refused with its own message; a value of 0.004 or an untracked
   car archives directly. The Indexa import, fed canned `Performance` values:
   missing snapshots upserted, the row created and *tracked since* set; a
   missed month end healing in value and flow; a missing key and a null flow field both read as 0; a
   refused row, or an empty `portfolios`, leaving the previous state whole; a
   mixed inflow-and-outflow day giving two rows; the cached balance taken from
   the latest-dated row.

   Engine tests: the worked example pinned to the cent, a window straddling
   *tracked since*, a flow on the baseline date, a non-EUR account, an emptied
   account, an archived tracked account in the year before it was archived, a
   bank account that appears mid-window (the headline counts only changes from
   its baseline), an account opened in July (the split must still cover January
   to June) with its first-year return, an existing account added in March (the
   answer "no" must write no flow), the current year ending at the oldest
   latest snapshot (a stale bank account sets it, and is named) and, in early
   January, the cut date falling in the previous
   year, a bank series that is flat-padded back to the window start (the
   baseline must come from the query, not the series), a bank account linked
   after a closed year (that year keeps its split), a negative baseline, Indexa
   history older than the first bank account (that year stays unsplit), a
   headline that equals the figures plus the unsplit line, and the return floor
   (4,000 into an empty account on 20 December with 8 of gain shows "—").
2. **Deposit suggestions.** A rule (pattern on description or counterparty →
   investment account) suggests a flow for each matching bank transaction, shown
   as pending and written only on confirm, like label suggestions: a sync never
   records money behind your back. Removes most manual typing. By then most
   deposits already have a flow, typed on the form with the balance's date
   while the bank transaction has its real one, so a transaction is **not
   suggested** when that account holds a flow of the same amount in the same or
   the adjacent month; the pending item offers to re-date that flow to the
   bank's date instead. Otherwise turning suggestions on would double every
   month already filled in.
3. **Dividends as an event** on opted-in manual accounts: the three-way split
   in the Savings card. Fees are not a separate input: one charged inside the
   account is already part of the price change, and one paid from the bank is
   already a cost.
4. **Later, if wanted:** trades via a broker CSV, a price source, and cost
   basis through *traspasos* for a "net if cashed out" figure. Not started
   until phase 1 has been used for a few months.

Docs touched when it ships: `docs/requirements.md`, `docs/architecture.md`
(the Indexa section, which stops saying only `/portfolio` is called, and the
LeanFin route list, whose archive line changes and which gains the Invest
routes), the LeanFin README and its screenshots.
