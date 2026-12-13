# Idea 07: LeanFin — an Invest tab: where did this year's savings come from?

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
earnings − costs   = savings − investment gain          (what is left)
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

### The identity

For a window `(a, b]` (dates after `a`, up to and including `b`), with `V(d)`
the value of an account on `d` (last entry on or before `d`, as in the Balance
tab) and `B(d)` a bank balance:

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

Gain per period is in euros and exact. The percentage uses **Modified Dietz**
per month, `r = G / (V(a) + Σ wᵢ·flowᵢ)` with `wᵢ` the fraction of the period
left after the flow, and chains the months into a year as `Π(1+rᵢ) − 1`. That is
the standard approximation when you know the flows but only month-end values,
which is exactly your situation. If the denominator is not positive (an
emptied account) the return shows "—" rather than a nonsense number.

### Tracking starts somewhere

Your manual accounts have months of history with no flows recorded; computing
gains over it would call every past deposit a gain. So an investment account
has a **tracked since** date that acts as its baseline: `V` on that date is the
starting value (0 if the account has no entry on or before it), gains are
computed from it forward, and flows dated on or before it are ignored because
the value already contains them.

- **Indexa:** the day before the first valuation, when the account held
  nothing. Its opening deposit is then a flow like any other, which also
  matches the bank-side outflow it caused.
- **Manual account:** you pick it when you opt the account in, defaulting to
  the last entry before 1 January, so "this year" works at once. Last year can
  be filled in later by moving the date back and adding that year's flows. An
  account opened *during* the tracked period is tracked from the day before
  its first entry, and its first value is recorded as a deposit.
- **The split needs every account tracked.** The Savings card splits only
  from the *latest* tracked-since date among the tracked accounts, because
  before it some deposits are unknown and would read as costs. Earlier months
  show the change in balances, unsplit. With the defaults this never touches
  the current year.

## Proposed UX

### Invest tab (`/leanfin/invest`)

A new nav item after Balance. One year at a time, `◀ 2026 ▶` (buttons, so
the nav swipe is not involved), month buckets. The running month is labelled
as partial.

1. **Savings card.** The year's savings as the headline, with three figures
   under it: earnings − costs, investment gain, tax on withdrawals. Below, a
   chart of monthly stacked bars (earnings − costs, gain, tax) with a line for
   cumulative savings. Tapping a month lists that month's gain per account
   and the flows behind it, as the Balance chart lists transactions.
2. **By account.** One row per tracked account: value, invested to date,
   gain this year, return this year, and gain since tracking began. A
   `table-cards` table, so it collapses to cards on a phone.
3. **Invested vs value.** A stacked area for one account (a dropdown, "All"
   by default): invested capital underneath, gain on top, so the top edge is
   the value. A gain below zero cuts into the invested band. Beside it, the
   monthly gain per account as bars, and the monthly return.
4. **Money moved.** The year's flows, newest first, with add and delete for
   manual ones. Indexa's, once synced, are shown read-only.

An Indexa or investment-category account that is not tracked yet is listed
with a "Start tracking" button, because deposits to an untracked account read
as costs (see the limits below). A tracked manual account that gained a lot
but has no money moved this year says so, which is the quickest way to spot a
forgotten deposit.

### Recording money moved (manual accounts)

The monthly **Update value** form gets two optional fields under the value:

- **Deposited (+) or withdrawn (−) since the last entry**, saved as a flow
  dated on the same as-of date as the balance.
- **Tax withheld**, shown only when the amount is negative.

Leave them empty and nothing is recorded, so the monthly routine is the same
as today plus one number when money moved. When the real date matters (a
deposit made on the 5th, or one that crosses a month end), add it from the
Invest tab's "Money moved" card with its own date instead. A fund-to-fund
*traspaso* is entered as a withdrawal on one account and a deposit on the
other, with the same amount and no tax. They cancel in the identity, so
nothing marks them as special yet.

**The date of an entry is the day the balance is *as of*.** A balance written
on 2 March for the end of February should be dated 28 February, which the
form already allows (back-dated entries are history). Otherwise a month's gain
lands in the next one.

### Indexa

Nothing to type. Linking an account sets *tracked since* to the day before its
first valuation and backfills its flows from the history that is already
fetched for the balance backfill. The daily sync keeps them current.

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

| | Flows only (v1) | + dividends and fees | + trades and prices |
| --- | --- | --- | --- |
| Gain per month and year (Q1, Q2) | exact | exact | exact |
| Price change *vs* dividends | one number | **split** | split |
| Realised *vs* unrealised gain | no | no | yes (FIFO) |
| Result per holding, allocation | no | no | yes, needs prices |
| Replaces the monthly balance | no | no | only with a price feed |
| Help with the tax return | no | dividend total | gains by FIFO lot |
| Typing | 1 number + deposits | + 1 or 2 numbers a month | every trade, or a broker CSV |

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

**Recommendation.** Ship flows (v1). Then add dividends and fees as the first
events, only on accounts that want them. Hold trades and prices until a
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

-- Money crossing the boundary of an investment account, at market value.
CREATE TABLE leanfin_investment_flows (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES leanfin_accounts(id) ON DELETE CASCADE,
    date       TEXT    NOT NULL,             -- YYYY-MM-DD
    amount     REAL    NOT NULL CHECK (amount <> 0),  -- + into the account, − out
    tax        REAL    NOT NULL DEFAULT 0 CHECK (tax >= 0),
    source     TEXT    NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'indexa')),
    note       TEXT
);
CREATE INDEX idx_investment_flows_account_date
    ON leanfin_investment_flows(account_id, date);
-- Re-syncing the same Indexa day replaces it instead of duplicating it.
CREATE UNIQUE INDEX idx_investment_flows_indexa_day
    ON leanfin_investment_flows(account_id, date) WHERE source = 'indexa';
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
  Accounts that are not `EUR`, not owned by the user or archived are skipped.
- `invest.rs` (routes): the page, a `/invest/data` JSON endpoint behind
  `call_script` like Balance, and the flow create and delete handlers. Every
  handler checks that the account belongs to the user and is tracked, since an
  account id in a form is user input.
- `ops.rs`: `record_investment_flow` and `track_investment`, called by both the
  handlers and the command bar ("deposited 500 into Indexa").
- Handlers escape every string they print (account names, flow notes) with
  `components::html_escape`.
- `static/invest.js` reads its base path and options from data attributes and
  its data from a `call_script` payload. A test asserts the attributes are
  still rendered. Classes are prefixed `leanfin-invest-`, the table uses the
  shared `table-cards`.
- New strings go in `i18n.rs`, EN and ES.
- Indexa: `PortfolioPoint` keeps `inflows`, `outflows`, `tax_outflows`;
  `backfill_indexa_history` writes flows and `tracked_since`; the daily sync
  writes the day's flow.

## Failure modes and limits

| Situation | What happens |
| --- | --- |
| A deposit is forgotten | It counts as gain, and earnings − costs is lower by the same amount. A month with a large return and no flow is the tell; the later suggestions from bank transfers are the real fix |
| A deposit is entered twice | The opposite error, same size |
| A *traspaso* in transit across a month end (a few days) | Enter each leg on the day it shows in that account's balance. Earnings − costs dips by the amount for that month and recovers the next; the year is unaffected |
| Bank and provider disagree on the date of a transfer by a day or two | The amount can sit in the neighbouring month; a year total is unaffected |
| Balance typed a few days late with the wrong as-of date | The month's gain lands in the next month: see "the date of an entry" above |
| An investment account is not tracked | Deposits to it leave the bank and are not flows, so they read as costs. The tab lists untracked Indexa and investment-category accounts with a "Start tracking" button |
| A tracked account in a non-EUR currency | Skipped, like the aggregated balance, so its deposits read as costs too |
| Indexa unreachable | The tab shows what it has; a later sync fills the gap (see the open question below) |
| Tracking is stopped on an account | Its flows stay; tracking again restores the view |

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
  choice on manual accounts and does not exist for Indexa ones, and *tracked
  since* needs a home anyway. One table holds both, and leaves `Account` (a
  `FromRow` struct) alone.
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

Open question for phase 0: whether Indexa's `inflows`, `outflows` and
`tax_outflows` are the day's amounts or running totals. If the day's, the
daily `/portfolio` call is enough. If running totals, the daily sync should
call `/performance` (one call per account per day) and upsert the last week of
flows, which also repairs a missed cron run.

## Implementation plan

Each phase ships on its own and is useful without the next one.

0. **Measure, no code.** From the stored `/portfolio` payloads (kept 120
   days) compare `inflows`, `outflows` and `tax_outflows` on consecutive days
   with a known deposit; fetch one `/performance` and compare
   `return.net_amounts` with the daily figures and `return.pl` with the gain
   the identity would give. This decides how the daily sync records flows.
1. **Engine, tables, Invest tab, manual flows.** The migration; `services::invest`
   with unit tests; the tab (savings card, by-account table, invested-vs-value
   chart, money-moved list); opt-in with *tracked since*; the two fields on
   the Update value form; `ops` actions. All three accounts work from here,
   Indexa's flows typed by hand. Integration tests: the tab renders for a
   seeded user; another user's account and flow ids are refused (404, not a
   silent empty page); names and notes are escaped; amount, date and tax
   validation; the script's data attributes are rendered. The engine tests pin
   the worked example above to the cent, a window straddling *tracked since*,
   a flow on the baseline date, a non-EUR account, and an emptied account.
2. **Indexa flows.** Parse the extra fields, backfill flows and
   *tracked since* at link time, record them in the daily sync (as phase 0
   decides). For an account already tracked by hand in phase 1, a one-off
   step swaps its hand-typed flows for Indexa's, and shows where the two
   disagreed first, so nothing is counted twice and the typing doubles as a
   check on the parser.
3. **Deposit suggestions.** A rule (pattern on description or counterparty →
   investment account) suggests a flow for each matching bank transaction, shown
   as pending and written only on confirm, like label suggestions: a sync never
   records money behind your back. Removes most manual typing.
4. **Dividends and fees as events** on opted-in manual accounts: the three-way
   split in the Savings card.
5. **Later, if wanted:** trades via a broker CSV, a price source, and cost
   basis through *traspasos* for a "net if cashed out" figure. Not started
   until phase 1 has been used for a few months.

Docs touched when it ships: `docs/requirements.md`, the LeanFin README and its
screenshots.
