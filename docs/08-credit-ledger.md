# Host credit ledger

The credit ledger is an optional player bank for a host who holds money
for players or lets them play now and settle later. It is **off by
default**; most deployments never need it.

- [What the balance means](#what-the-balance-means)
- [Turn the module on or off](#turn-the-module-on-or-off)
- [Open the ledger](#open-the-ledger)
- [Set your credit policy](#set-your-credit-policy)
- [Record transactions](#record-transactions)
- [Debt ageing and overdue debts](#debt-ageing-and-overdue-debts)
- [Interest](#interest)
- [Statements and payment notices](#statements-and-payment-notices)
- [Import an existing statement](#import-an-existing-statement)
- [Credit in the tournament control room](#credit-in-the-tournament-control-room)
- [Exports, imports and backups](#exports-imports-and-backups)
- [Privacy](#privacy)

## What the balance means

Each player has one signed balance:

| Balance | Meaning |
| --- | --- |
| Positive, e.g. `$50.00` | Money you hold **on deposit** for the player. |
| Zero | You are **square**. |
| Negative, e.g. `-$50.00` | The player **owes you** $50.00. |

The balance is always the sum of the player's ledger entries. Entries
are never edited or deleted; see
[Record transactions](#record-transactions) for how corrections work.

> **Warning:** credit entries are bookkeeping only. They never touch a
> tournament's prize pool, bounty pool or payouts, and recording a
> borrow does not register the player or buy them in. You still record
> the buy-in, rebuy or re-entry in the tournament itself.

## Turn the module on or off

Enable it in any one of these ways, then **restart the server** — the
setting is read at startup:

```sh
poker-clock serve --credit
CREDIT_ENABLED=1 poker-clock serve
```

```toml
# In the config file (see Configuration)
[modules]
credit = true
```

With Docker, pass `-e CREDIT_ENABLED=1` (or append `--credit` after the
image name). If you run Poker Clock as a service, edit the config file
or environment and restart the service; see
[Running as a service](04-running-as-a-service.md).

To turn it off again, remove the flag/env/config entry and restart, or
force it off for one run with `--no-credit`, which overrides the config
file and the environment variable.

While the module is off:

- credit pages and API routes return **404**;
- the admin UI shows no credit surfaces at all — no Credit page, no
  control-room balances;
- exports omit credit data (see
  [Exports, imports and backups](#exports-imports-and-backups));
- a fresh database does not even create the credit tables.

Turning the module off does **not** delete anything. Existing credit
tables and data are left untouched, so turning it back on restores the
ledger exactly as it was.

## Open the ledger

1. Go to **Admin → Credit**, or open `/admin/credit` directly.
2. The **Accounts** table lists every player with their balance,
   status (Owes host / On deposit / Square), debt age, and credit
   limit with remaining headroom. An **overdue** badge marks debts
   past the grace period.
3. The chips at the top total what is owed to you, what you hold for
   players, and the net.
4. Click **Open** on a player to record transactions, see their
   history, and produce statements.

Credit is admin-only. Nothing from the ledger appears on the clock,
dashboard, standings or any other public page.

> **Warning:** if other people can reach the server on your network,
> set an admin PIN. Without one, anyone who can open the admin pages
> can read and change the ledger. See
> [Configuration](03-configuration.md).

## Set your credit policy

The **Credit policy** card at the bottom of the Credit page controls
statements, warnings and limits for the whole ledger. Change what you
need and click **Save policy**.

| Setting | Default | What it does |
| --- | --- | --- |
| Host name (statements) | `Host` | Your name as it appears on statements, e.g. "owed to Alex". Required, up to 200 characters, no newlines, and it must not contain the phrases "owed to" or "owes you" — statement import reads the balance line back, so those would be ambiguous. |
| Currency symbol | `$` | Prefix for every amount, on screen and on statements. 1–8 letters or currency symbols: `$`, `€`, `£`, `kr` and `CHF` all work, including letter symbols, and all round-trip through statement import. No digits, spaces or signs. |
| Transactions on a statement | `17` | How many recent transactions a statement lists (1–200). Older activity collapses into the statement's Prior Balance row. |
| Grace period (days) | `21` | How long a debt may sit unpaid before it flags **overdue** and interest starts to accrue. `0` means debts are overdue (and interest-bearing) immediately. |
| Interest (% per year, 0 = off) | `0` (off) | Annual rate for [interest](#interest). Leave at `0` to never charge interest. |
| Remind borrowers to repay the same night at cash-out | On | Shows you a reminder after you record a borrow, and adds a same-night repayment line to statements where money is owed. |
| Default credit limit (blank = none) | *(blank — no limit)* | Host-wide maximum debt per player. A per-player limit overrides it. |
| Over-limit borrows | Warn, allow with confirmation | `Warn` asks you to confirm before recording an entry that takes a debt over its limit. `Block` refuses it outright. Applies to borrows **and** to negative adjustments. |
| Payment instructions | `Please arrange payment with {host}.` | Printed on a statement only when the player owes you money. Supports the placeholders below. |

Payment-instructions placeholders, replaced when a statement is
generated:

- `{host}` — the host name from the policy;
- `{player}` — the player's name;
- `{amount}` — the amount owed, with the currency symbol, e.g.
  `$120.00`.

For example: `{player}, please send {amount} to {host} before the next
game.` Two restrictions keep statements re-importable: the instructions
must not contain a line starting with `CURRENT BALANCE:` or containing
`Prior Balance`.

### Per-player account settings

Open a player to set, under their transaction form:

- **Credit limit (blank = host default)** — overrides the default limit
  for this player only. Blank means "use the host default"; if there is
  no host default either, the player has no limit. The Accounts table
  shows the effective limit and the headroom left under it.

Click **Save account settings** to apply.

## Record transactions

1. Open the player from the Accounts table.
2. Choose the **Transaction** type, enter the **Amount**, and
   optionally a **Note** (up to 500 characters).
3. Leave **When** blank for now, or set a date and time to backdate the
   entry (rules below).
4. Click **Record**. If a policy warning applies, you are shown the
   warning and asked whether to record anyway.

| Type | Statement wording | Effect on balance |
| --- | --- | --- |
| Deposit (player gives host cash) | Deposited | Increases it — you now hold more of their money. |
| Withdraw from deposit | Withdrew | Decreases it. Cannot exceed the deposit held **as of the entry's date**; record any excess as a borrow instead. |
| Borrow (player owes host) | Borrowed | Decreases it, creating or growing a debt once any deposit is used up. Subject to the credit limit and the same-night reminder. |
| Paid back | Paid Back | Increases it — a repayment, or cash handed over to settle up. |
| Adjustment (signed) | Adjustment | Increases or decreases it by the signed amount you enter (use a negative amount to reduce the balance). For corrections and opening balances. A negative adjustment creates debt just like a borrow, so the credit limit applies to it. |
| Interest | Interest | Decreases it. You cannot enter this by hand; it is created only by [posting accrued interest](#interest). |

Enter amounts as positive numbers for every type except Adjustment,
which takes a sign. Zero amounts are rejected.

### The ledger is immutable — void, don't delete

History rows are never edited or deleted. To correct a mistake:

1. Find the entry in the player's **History**.
2. Click **Void** and confirm.

Voiding records an offsetting adjustment entry (marked "(void)" in the
history, noted "Void of transaction #…") dated now; the original stays
visible, so the full story is preserved and the balance returns to what
it would have been. A transaction can be voided only once.
A void cannot itself be voided. To restore a charge, record a fresh
transaction or use **Post accrued interest** for a voided interest charge.

When a correction would increase debt beyond the player's credit limit,
review the projected balance before confirming. This also applies in
block mode so the host can correct a genuine ledger error.

Voiding either entry of a settle-up payment reverses both sides together.
Check **Paid outside the ledger** only if the players settled separately.
Otherwise the transfer returns to unpaid. Cancelling leaves both accounts
and the checklist unchanged.

> **Warning:** because voids and corrections are new entries dated when
> you make them, a statement you already sent will not match the
> ledger afterwards. Send a fresh statement after correcting an entry
> a player has seen.

### Dates: backdating and future dates

- **No future-dated entries.** An entry dated in the future is
  rejected (a few minutes of clock skew is allowed). A future deposit
  must not "pay" today's debt.
- **Backdating is allowed**, for example to record last week's game.
  A backdated withdrawal must leave enough funds for later withdrawals
  and cannot leave an outstanding debt.
  Debt ageing and interest are computed from the entry's date, so a
  backdated borrow ages from that date.
- **Backdating to before the last interest posting** asks for
  confirmation first, because it changes the ageing that posting was
  based on. The backdated debt still accrues interest from its own
  grace-period expiry; it is not silently covered by the earlier
  posting.
- A backdated withdrawal is checked against the deposit as it stood on
  that date, so it cannot spend a deposit that had not happened yet.

### Linking an entry to a tournament

Entries recorded with the control-room quick actions (see
[Credit in the tournament control room](#credit-in-the-tournament-control-room))
are linked to that tournament. Entries recorded on the Credit page are
not linked to any tournament. The link is for your records; it does not
affect the tournament's money.

## Debt ageing and overdue debts

When a player owes money, the ledger tracks *which* borrowing is still
unpaid, oldest first (FIFO):

- Money coming in (deposits, repayments, positive adjustments) first
  pays any posted interest, then the **oldest** unpaid principal, and
  only then becomes deposit.
- Money going out (withdrawals, borrows, negative adjustments) spends
  any deposit first; only the remainder becomes new debt, dated with
  that entry.

So a player who borrowed in March and again in May, then repaid half,
still owes the May borrowing — the March debt is settled first.

The Accounts table shows **Debt age**: whole days since the oldest
unpaid principal was borrowed. Once the debt age exceeds the grace
period, the account is flagged **overdue** in the Accounts table, in
the player's summary, and in the control room.

## Interest

Interest is off unless you set a rate in the policy. When it is on:

- It is **simple interest** — charged on unpaid principal only, never
  on interest itself.
- It accrues only for whole days **past the grace period**, per unpaid
  borrowing, from that borrowing's own grace expiry.
- It is never charged automatically. The player's summary shows the
  accrued amount ("accrued interest $X") as a preview, and a **Post
  accrued interest** button appears when there is something to post.
  Nothing is owed until you click it and confirm; posting records an
  Interest entry for the accrued amount.
- Posting covers interest through the moment you post. A later preview
  only accrues days after that, so the same days are never charged
  twice.
- **Voiding an interest posting makes its period chargeable again**:
  the accrued preview reappears for those days, and you can post it
  again if the void was a mistake.
- Statements for a player who owes money note the rate and grace
  period, e.g. "Interest of 10% per year applies to balances unpaid
  after 21 days."

> **Warning:** agree the rate and grace period with your players before
> you post interest, and check the preview amount before confirming.
> A posted interest entry increases what the player owes; the only way
> back is to void it.

## Statements and payment notices

Open a player and use the buttons above their account settings:

- **Statement .txt** — download a plain-text statement named
  `<Player Name>.txt`.
- **Copy statement** — copy the same text to the clipboard, ready to
  paste into a message. If the browser blocks automatic copying, use
  **Copy** on the selected text that appears below the buttons.
- **Email statement** — shown only when the player has an email
  address on file. It opens your mail program with a prefilled message
  (subject "Credit statement", statement as the body) for you to review
  and send. If no mail app opens or the draft is truncated, copy the
  statement into a new message in your mail app.
- **Download all statements (.txt)** — on the Accounts card, downloads
  every player's statement in one combined `credit-statements.txt`,
  each headed by the filename it would have on its own. Players with no
  transactions are skipped.

The browser supplies its time zone so each transaction shows the UTC
offset in effect on that date, including daylight saving changes. API
clients can send `time_zone=America/Toronto` or request the older layout
with `tz_offset_minutes`. The example below uses that older layout.

```text
CURRENT BALANCE: $   120.00 owed to Host


Recent Transactions:

DATE/TIME               DESCRIPTION         WITHDRAWLS      DEPOSITS               BALANCE
---------------------   ---------------    -----------   -----------        --------------
2026-12-18 09:41 PM     Borrowed           -$   120.00                        -$    120.00
                        Prior Balance                                          $      0.00

Please arrange payment with Host.
Please repay borrowed funds the same night at cash-out when you can.
```

(The column header really is spelled `WITHDRAWLS` — that is the
established format, and statement import expects it.)

- The first line is the current balance, in one of three forms:
  `CURRENT BALANCE: $ 120.00 owed to <host>` when the player owes you,
  `CURRENT BALANCE: $ 50.00 <host> owes you` when you hold their
  deposit, or `CURRENT BALANCE: We are all square` at zero.
- **Recent Transactions** lists up to the policy's statement count,
  **newest first**, each with its running balance after that entry.
  Amounts that reduce the balance sit in the withdrawals column;
  amounts that increase it sit in the deposits column.
- The **Prior Balance** row shows the balance before the oldest listed
  transaction, so the listed rows always add up from prior balance to
  current balance.
- When money is owed, your payment instructions (with placeholders
  filled in), the same-night repayment line (if enabled) and the
  interest line (if a rate is set) follow the table. When the player
  is square or in credit, none of those lines appear.
- Dates and times are rendered in your browser's time zone.

## Recording transactions safely

The ledger stores signed integer cents. Enter plain amounts such as
`1000.25` without currency symbols or thousands separators. A backdated
borrow or adjustment cannot leave a later ordinary withdrawal unfunded.

The browser reuses an operation ID when you retry the same entry on the
same page after losing a response. After a reload, check the account or
cash session before retrying. API clients can include `operation_id` on
credit transaction and cash entry creation. Generate a unique ID per
entry using 1–128 letters, digits, hyphens or underscores. Resend the
same ID and fields for retries, including when adding `confirm: true`.
Reusing the ID for a different amount or target returns HTTP 409.

## Import an existing statement

Moving from a spreadsheet or a different app? Use
[credit migration](10-data-and-backups.md#credit-migration) to load a
signed opening balance or transaction history into an empty account.
A positive balance is money held for a player, a negative balance is
money the player owes. Leave out buy-ins already paid in cash.

If you kept statements in this same text format before using the
ledger — your own earlier statements, for example — you can seed a
player's account from one:

1. Open the player. The account must have **no transactions yet**;
   import only seeds an empty account, so an existing book can never be
   silently doubled.
2. Under **Import an existing statement**, choose the `.txt` file.
3. Click **Import statement**.

List transactions newest first. Include at least one dated transaction
for a nonzero balance. For a balance without history, use a dated opening
balance in starter data. Use an explicit offset such as
`2026-11-01T01:30:00-04:00` for ambiguous local times. Invalid dates and
timestamps more than five minutes in the future are rejected.

The import is **all-or-nothing** and the current-balance
line, every running balance and the prior balance must agree with each
other, amounts must match the direction of their description, and any
mismatch rejects the whole file with the offending line named — nothing
is partially imported. A non-zero prior balance becomes an opening
adjustment entry, so the seeded balance matches the statement exactly.
Letter currency symbols (`kr`, `CHF`) import the same way as `$` or
`€`. Imported interest lines are treated as already charged through
their date, so interest is not charged twice for that period.

> **Warning:** import is a one-way seed. Once the account has
> transactions — including imported ones — you cannot import another
> statement into it. Check you have the right file and the right player
> before importing; undoing a wrong import means voiding entries one by
> one.

## Credit in the tournament control room

With the module enabled, each tournament's control room shows a **Host
credit** card listing the entered players' balances and status, with an
overdue badge where it applies, and a link to the full ledger. Quick
actions on each row:

- **Borrow**, **Paid back**, **Withdraw** — prompt for an amount and
  record the entry, linked to this tournament.

As on the Credit page, over-limit warnings ask for confirmation, `block` mode refuses, and a
borrow shows the same-night reminder when enabled. Balances are
admin-only and never part of the public clock feed. As everywhere,
these entries never change the prize or bounty pools. See
[Running the clock](06-running-the-clock.md) for the rest of the
control room.

## Exports, imports and backups

- With the module **enabled**, credit settings, account limits and transactions travel in **all-data** and
  **players** JSON exports from **Admin → Import & export**. Re-importing
  dedupes them, so importing the same file twice does not double the
  ledger. The preview lists policy and account changes. Select **Replace
  local credit policy** to apply those changes. Otherwise local settings
  remain in effect and transactions still import.
- Importing a file that carries credit data while the module is **off**
  skips the ledger — the import report says so — and imports everything
  else. Enable the module and import again if you want the credit data.
- Exports made before the credit module existed, or while it was off,
  import unchanged.
- A database backup (`poker-clock backup`) includes the credit tables
  with everything else, whether or not the module is currently
  enabled. See [Data and backups](10-data-and-backups.md).

> **Warning:** exports and backups that include the ledger contain
> players' debts, deposits and notes. Treat them as private financial
> records: store them somewhere only you can read, and think twice
> before sending one to anyone. The same goes for statements — each
> one is meant for that player only.

## Privacy

- The ledger is visible only on admin pages and admin API routes;
  balances never appear on the clock, dashboard, standings, player
  stats pages or the public API.
- Set an admin PIN if anyone else is on the network, and remember the
  plain-HTTP TV port does not serve admin pages unless you explicitly
  enabled `--http-admin` — see
  [Mobile and PWA](09-mobile-and-pwa.md).
- Player email addresses and notes, used for the **Email statement**
  button, are likewise admin-only when a PIN is set.
- Statements, the combined statements file, exports and backups are
  plain files once downloaded. Their privacy is up to where you put
  them.

---
[← Manual home](README.md) · [Previous: Players and seasons](07-players-and-seasons.md) · [Next: Mobile and PWA](09-mobile-and-pwa.md)
